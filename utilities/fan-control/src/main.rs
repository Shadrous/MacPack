use std::os::fd::AsRawFd;
use std::os::unix::fs::PermissionsExt;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::{
    io::{BufRead, BufReader, Write},
    os::unix::net::{UnixListener, UnixStream},
    process::{Command, Stdio},
    time::Duration,
};
const HELPER: &str = "/Library/PrivilegedHelperTools/local.fan-control.helper";

enum Event {
    Connected(UnixStream),
    Status(String),
    Closed,
    Command(String),
    Quit,
}
fn serve(
    first: u8,
    tx: async_channel::Sender<Event>,
    cancel: Arc<AtomicBool>,
) -> Result<(), String> {
    if !std::path::Path::new(HELPER).is_file() {
        return Err("Install the fan helper first (see README).".into());
    }
    let dir = tempfile::Builder::new()
        .permissions(std::fs::Permissions::from_mode(0o700))
        .prefix("fan-control-")
        .tempdir_in("/tmp")
        .map_err(|e| e.to_string())?;
    let path = dir.path().join("control");
    let listener = UnixListener::bind(&path).map_err(|e| e.to_string())?;
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let script = format!(
        "do shell script \"{} {} \" with administrator privileges",
        HELPER,
        path.display()
    );
    let mut auth = Command::new("/usr/bin/osascript")
        .args(["-e", &script])
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let stream = loop {
        if cancel.load(Ordering::Acquire) {
            let _ = auth.kill();
            let _ = auth.wait();
            return Ok(());
        }
        match listener.accept() {
            Ok((s, _)) => {
                let (mut uid, mut gid) = (0, 0);
                if unsafe { libc::getpeereid(s.as_raw_fd(), &mut uid, &mut gid) } == 0 && uid == 0 {
                    break s;
                }
                continue;
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(e) => return Err(e.to_string()),
        }
        if auth.try_wait().map_err(|e| e.to_string())?.is_some() {
            let output = auth.wait_with_output().map_err(|e| e.to_string())?;
            return Err(format!(
                "Authorization: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    let mut writer = stream.try_clone().map_err(|e| e.to_string())?;
    writer.write_all(&[first]).map_err(|e| e.to_string())?;
    tx.send_blocking(Event::Connected(writer))
        .map_err(|e| e.to_string())?;
    let mut finished = false;
    for line in BufReader::new(stream).lines() {
        let line = line.map_err(|e| e.to_string())?;
        finished = line == "Default" || line.starts_with("Error:");
        tx.send_blocking(Event::Status(line))
            .map_err(|e| e.to_string())?;
    }
    let _ = auth.wait();
    if finished {
        Ok(())
    } else {
        Err("Fan helper disconnected. Check the hardware mode with --status.".into())
    }
}

fn run() -> Result<(), String> {
    let state = fan_control::Fans::discover()?.status()?;
    if !state.iter().all(|fan| fan.automatic()) {
        return Err("Another controller owns a fan".into());
    }
    let (tx, rx) = async_channel::unbounded();
    let input = tx.clone();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            if input.send_blocking(Event::Command(line)).is_err() {
                return;
            }
        }
        let _ = input.send_blocking(Event::Quit);
    });
    let mut socket: Option<UnixStream> = None;
    let cancel = Arc::new(AtomicBool::new(false));
    let mut running = false;
    let mut quitting = false;
    println!("ready Default");
    while let Ok(event) = rx.recv_blocking() {
        match event {
            Event::Quit => {
                quitting = true;
                cancel.store(true, Ordering::Release);
                if !running {
                    break;
                }
                if let Some(stream) = &mut socket {
                    let _ = stream.shutdown(std::net::Shutdown::Write);
                }
            }
            Event::Closed => {
                running = false;
                socket = None;
                if quitting {
                    break;
                }
                let automatic = fan_control::Fans::discover()?
                    .status()?
                    .iter()
                    .all(|f| f.automatic());
                if !automatic {
                    return Err("Automatic fan control could not be confirmed".into());
                }
                println!("preset Default");
            }
            Event::Connected(s) => {
                if quitting {
                    let _ = s.shutdown(std::net::Shutdown::Write);
                }
                socket = Some(s);
            }
            Event::Status(line) => {
                if let Some(error) = line.strip_prefix("Error:") {
                    println!("error {}", error.trim());
                } else if line != "Default" {
                    println!("preset {line}");
                }
            }
            Event::Command(line) if !quitting => {
                let mode = match line.as_str() {
                    "Turbo" => b'T',
                    "Silent" => b'S',
                    "Default" => b'D',
                    _ => continue,
                };
                if let Some(stream) = &mut socket {
                    stream.write_all(&[mode]).map_err(|e| e.to_string())?;
                } else if !running && mode != b'D' {
                    running = true;
                    let (tx, cancel) = (tx.clone(), cancel.clone());
                    std::thread::spawn(move || {
                        if let Err(e) = serve(mode, tx.clone(), cancel) {
                            let _ = tx.send_blocking(Event::Status(format!("Error: {e}")));
                        }
                        let _ = tx.send_blocking(Event::Closed);
                    });
                }
            }
            _ => {}
        }
    }
    Ok(())
}
fn main() {
    if let Err(error) = run() {
        println!("error {error}");
        std::process::exit(1);
    }
}
