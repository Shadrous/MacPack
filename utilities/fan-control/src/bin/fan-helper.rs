use fan_control::Fans;
use objc2_foundation::NSProcessInfo;
use std::sync::atomic::{AtomicBool, Ordering};
use std::{
    fs::File,
    io::{ErrorKind, Read, Write},
    os::{fd::AsRawFd, unix::net::UnixStream},
    time::Duration,
};

static STOP: AtomicBool = AtomicBool::new(false);
extern "C" fn stop(_: i32) {
    STOP.store(true, Ordering::Relaxed);
}
fn lock_session() -> Result<File, String> {
    let lock = File::open(std::env::current_exe().map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        return Err("Fan Control already has an active session".into());
    }
    Ok(lock)
}
fn session(socket: &mut UnixStream) -> Result<(), String> {
    let _lock = lock_session()?;
    for sig in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
        unsafe {
            libc::signal(sig, stop as *const () as libc::sighandler_t);
        }
    }
    let mut fans = Fans::discover()?;
    socket
        .set_read_timeout(Some(Duration::from_millis(500)))
        .map_err(|e| e.to_string())?;
    let thermal = NSProcessInfo::processInfo();
    let mut silent = false;
    let result = (|| {
        while !STOP.load(Ordering::Relaxed) {
            if silent && thermal.thermalState().0 != 0 {
                return Err("macOS reports thermal pressure. Silent released".into());
            }
            let mut cmd = [0];
            match socket.read(&mut cmd) {
                Ok(0) => break,
                Ok(_) => match cmd[0] {
                    b'D' => break,
                    b'S' | b'T' => {
                        silent = cmd[0] == b'S';
                        if silent && thermal.thermalState().0 != 0 {
                            return Err("Silent requires nominal thermal conditions".into());
                        }
                        fans.apply(!silent)?;
                        writeln!(socket, "{}", if silent { "Silent" } else { "Turbo" })
                            .map_err(|e| e.to_string())?;
                    }
                    _ => return Err("Invalid preset".into()),
                },
                Err(e)
                    if matches!(
                        e.kind(),
                        ErrorKind::TimedOut | ErrorKind::WouldBlock | ErrorKind::Interrupted
                    ) =>
                {
                    continue;
                }
                Err(e) => return Err(e.to_string()),
            }
        }
        Ok(())
    })();
    fans.restore()
        .map_err(|e| format!("Automatic control could not be confirmed: {e}"))?;
    result
}
fn main() {
    let Some(path) = std::env::args_os().nth(1) else {
        std::process::exit(2)
    };
    if path == "--restore-auto" {
        let result = lock_session().and_then(|_lock| Fans::discover()?.recover_automatic());
        if let Err(e) = result {
            eprintln!("{e}");
            std::process::exit(1)
        }
        return;
    }
    let Ok(mut socket) = UnixStream::connect(path) else {
        std::process::exit(1)
    };
    match session(&mut socket) {
        Ok(()) => {
            let _ = writeln!(socket, "Default");
        }
        Err(e) => {
            let _ = writeln!(socket, "Error: {e}");
        }
    }
}
