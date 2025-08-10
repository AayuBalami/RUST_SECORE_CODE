use std::fs::{self, File, OpenOptions};
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use std::process;

/// Append a timestamped, safe log entry to logfile.txt.
/// Always opens the file in append mode and flushes after write.
fn log_action(entry: &str) -> io::Result<()> {
    let mut log_file = OpenOptions::new()
        .create(true)
        .append(true)
        .open("logfile.txt")?;

    // Build a timestamp (seconds since epoch) to include in logs
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);

    // Use safe formatting (no direct user-controlled format strings).
    writeln!(log_file, "[{}] {}", ts, entry)?;
    log_file.flush()?;
    Ok(())
}

/// Copy file contents in a streaming, buffered way.
fn copy_file_stream(src: &Path, dst: &Path) -> io::Result<u64> {
    let src_file = File::open(src)?;
    let mut reader = BufReader::new(src_file);

    // Create/truncate the dst file
    let dst_file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(dst)?;
    let mut writer = BufWriter::new(dst_file);

    // Copy in chunks
    let mut buffer = [0u8; 8 * 1024];
    let mut total: u64 = 0;
    loop {
        let n = reader.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        writer.write_all(&buffer[..n])?;
        total += n as u64;
    }
    writer.flush()?;
    Ok(total)
}

/// Perform atomic backup: write to a temp file in the same directory, then rename.
/// This minimizes risk of partial backup files.
fn backup_file_atomic(src: &Path) -> io::Result<PathBuf> {
    if !src.exists() {
        return Err(io::Error::new(io::ErrorKind::NotFound, "source file not found"));
    }

    let mut backup = src.to_path_buf();
    let bak_name = format!(
        "{}.bak",
        backup.file_name()
            .and_then(|s| s.to_str())
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid filename"))?
    );
    backup.set_file_name(bak_name);

    // Create a temp name in the same directory to allow atomic rename
    let parent = src.parent().unwrap_or_else(|| Path::new("."));
    let pid = process::id();
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let tmp_name = format!(".{}.tmp.{}.{}", 
        backup.file_name().and_then(|s| s.to_str()).unwrap_or("backup"),
        pid,
        ts
    );
    let tmp_path = parent.join(tmp_name);

    // Copy into tmp file
    copy_file_stream(src, &tmp_path)?;

    // Atomically rename temp -> final backup
    fs::rename(&tmp_path, &backup)?;

    Ok(backup)
}

/// Restore from backup (reads <filename>.bak and copies to original filename).
fn restore_file_from_backup(target: &Path) -> io::Result<PathBuf> {
    let mut backup = target.to_path_buf();
    let bak_name = format!(
        "{}.bak",
        backup.file_name()
            .and_then(|s| s.to_str())
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid filename"))?
    );
    backup.set_file_name(bak_name);

    if !backup.exists() {
        return Err(io::Error::new(io::ErrorKind::NotFound, "backup file not found"));
    }

    // Restore by copying backup to target via a tmp then rename for atomicity
    let parent = target.parent().unwrap_or_else(|| Path::new("."));
    let pid = process::id();
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let tmp_name = format!(".{}.restore.tmp.{}.{}", 
        target.file_name().and_then(|s| s.to_str()).unwrap_or("restore"),
        pid,
        ts
    );
    let tmp_path = parent.join(tmp_name);

    copy_file_stream(&backup, &tmp_path)?;
    fs::rename(&tmp_path, target)?;

    Ok(target.to_path_buf())
}

/// Confirm deletion with the user (case-insensitive).
fn confirm_deletion(filename: &str) -> io::Result<bool> {
    println!("Are you sure you want to delete {}? (yes/no): ", filename);
    let mut input = String::new();
    io::stdin().read_line(&mut input)?;
    let resp = input.trim().to_lowercase();
    Ok(resp == "yes")
}

fn print_usage() {
    println!("Please enter your command (backup, restore, delete): ");
}

fn main() {
    if let Err(e) = real_main() {
        eprintln!("Error: {}", e);
        // Log the error safely (best-effort — ignore log errors here)
        let _ = log_action(&format!("Error: {}", e));
        // Exit with non-zero to indicate failure
        std::process::exit(1);
    }
}

fn real_main() -> io::Result<()> {
    // Prompt for filename
    print!("Please enter your file name: ");
    io::stdout().flush()?; // ensure prompt shows before input

    let mut filename = String::new();
    io::stdin().read_line(&mut filename)?;
    let filename = filename.trim();
    if filename.is_empty() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "filename cannot be empty"));
    }

    let target_path = Path::new(filename).to_path_buf();

    // Prompt for command
    print!("Please enter your command (backup, restore, delete): ");
    io::stdout().flush()?;
    let mut command = String::new();
    io::stdin().read_line(&mut command)?;
    let command = command.trim().to_lowercase();

    match command.as_str() {
        "backup" => {
            let backup_path = backup_file_atomic(&target_path)?;
            println!("Your backup created: {}", backup_path.display());
            log_action(&format!("Performed backup of {}", filename))?;
        }
        "restore" => {
            let restored = restore_file_from_backup(&target_path)?;
            println!("File restored from: {}.bak", filename);
            log_action(&format!("Performed restore of {}", filename))?;
        }
        "delete" => {
            if !target_path.exists() {
                return Err(io::Error::new(io::ErrorKind::NotFound, "target file not found"));
            }
            // Ask for confirmation
            if confirm_deletion(filename)? {
                fs::remove_file(&target_path)?;
                println!("File deleted.");
                log_action(&format!("Deleted file {}", filename))?;
            } else {
                println!("Deletion cancelled.");
                log_action(&format!("Deletion cancelled for {}", filename))?;
            }
        }
        other => {
            println!("Unknown command: {}", other);
            print_usage();
        }
    }

    Ok(())
}
