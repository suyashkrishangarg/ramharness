//! Lets this computer's browser open what runs in the Linux sandbox.
//!
//! There each command has a network of its own (its `localhost` is not this
//! computer's), so a site the agent starts could be seen by nobody. While a
//! sandboxed command of this process runs, every port it listens on is opened
//! here too, under the same number and on 127.0.0.1 only. The way goes in,
//! never out: the command reaches nothing it did not reach before.
//!
//! Each connection is a small process of its own ([`run_if_asked`]), because
//! only a process with one thread may move into another network.

/// The first argument of the process that carries one connection.
#[cfg(target_os = "linux")]
const CARRIER: &str = "__sandbox-door";

/// Looks after the doors from now on. Does nothing where the sandbox shares
/// this computer's `localhost`.
pub fn keep() {
    #[cfg(target_os = "linux")]
    linux::keep();
}

/// The ports of sandboxed commands that are open on this computer.
pub fn ports() -> Vec<u16> {
    #[cfg(target_os = "linux")]
    return linux::ports();
    #[cfg(not(target_os = "linux"))]
    Vec::new()
}

/// Carries a connection when this process was started for that. Called first
/// in `main`, before there are other threads.
pub fn run_if_asked() -> Option<std::process::ExitCode> {
    #[cfg(target_os = "linux")]
    {
        let arguments: Vec<String> = std::env::args().collect();
        if let [_, carrier, process, port] = arguments.as_slice()
            && carrier == CARRIER
        {
            let done = process
                .parse()
                .ok()
                .zip(port.parse().ok())
                .is_some_and(|(process, port)| linux::carry(process, port).is_ok());
            return Some(match done {
                true => std::process::ExitCode::SUCCESS,
                false => std::process::ExitCode::FAILURE,
            });
        }
    }
    None
}

#[cfg(target_os = "linux")]
mod linux {
    use std::collections::HashMap;
    use std::net::TcpListener;
    use std::net::TcpStream;
    use std::os::fd::AsRawFd;
    use std::os::fd::FromRawFd;
    use std::os::fd::OwnedFd;
    use std::process::Command;
    use std::process::Stdio;
    use std::sync::Arc;
    use std::sync::Mutex;
    use std::sync::Once;
    use std::sync::PoisonError;
    use std::sync::atomic::AtomicBool;
    use std::sync::atomic::Ordering;
    use std::time::Duration;

    /// `ioctl` of a namespace: the user namespace that owns it.
    const NS_GET_USERNS: libc::Ioctl = 0xb701;
    const LOOK: Duration = Duration::from_millis(700);

    struct Door {
        /// A process in the network the port is in.
        process: u32,
        open: Arc<AtomicBool>,
    }

    static DOORS: Mutex<Option<HashMap<u16, Door>>> = Mutex::new(None);

    pub fn ports() -> Vec<u16> {
        let doors = DOORS.lock().unwrap_or_else(PoisonError::into_inner);
        let mut ports: Vec<u16> = doors
            .iter()
            .flat_map(|doors| doors.keys().copied())
            .collect();
        ports.sort_unstable();
        ports
    }

    pub fn keep() {
        static STARTED: Once = Once::new();
        STARTED.call_once(|| {
            std::thread::spawn(|| {
                loop {
                    look();
                    std::thread::sleep(LOOK);
                }
            });
        });
    }

    /// Opens and closes doors after what listens now.
    fn look() {
        let listening = listening();
        let mut doors = DOORS.lock().unwrap_or_else(PoisonError::into_inner);
        let doors = doors.get_or_insert_default();
        doors.retain(|port, door| {
            let stays = listening.get(port) == Some(&door.process);
            if !stays {
                door.open.store(false, Ordering::SeqCst);
                // Wakes the thread that waits for a connection.
                let _ = TcpStream::connect(("127.0.0.1", *port));
            }
            stays
        });
        for (port, process) in listening {
            if doors.contains_key(&port) {
                continue;
            }
            // A port that is taken here keeps its owner.
            if let Ok(listener) = TcpListener::bind(("127.0.0.1", port)) {
                let open = Arc::new(AtomicBool::new(true));
                doors.insert(
                    port,
                    Door {
                        process,
                        open: open.clone(),
                    },
                );
                std::thread::spawn(move || welcome(&listener, process, port, &open));
            }
        }
    }

    fn welcome(listener: &TcpListener, process: u32, port: u16, open: &AtomicBool) {
        let Ok(program) = std::env::current_exe() else {
            return;
        };
        while let Ok((stream, _)) = listener.accept() {
            if !open.load(Ordering::SeqCst) {
                return;
            }
            let Ok(other) = stream.try_clone() else {
                continue;
            };
            let carrier = Command::new(&program)
                .args([super::CARRIER, &process.to_string(), &port.to_string()])
                .stdin(Stdio::from(OwnedFd::from(stream)))
                .stdout(Stdio::from(OwnedFd::from(other)))
                .stderr(Stdio::null())
                .spawn();
            if let Ok(mut carrier) = carrier {
                std::thread::spawn(move || carrier.wait());
            }
        }
    }

    /// The ports sandboxed processes below this one listen on, each with a
    /// process that is in its network.
    fn listening() -> HashMap<u16, u32> {
        let network = |process: &str| std::fs::read_link(format!("/proc/{process}/ns/net")).ok();
        let own = network("self");
        let mut found = HashMap::new();
        let mut seen = Vec::new();
        for process in below(std::process::id()) {
            let Some(theirs) = network(&process.to_string()) else {
                continue;
            };
            if Some(&theirs) == own.as_ref() || seen.contains(&theirs) {
                continue;
            }
            seen.push(theirs);
            for table in ["tcp", "tcp6"] {
                let text = std::fs::read_to_string(format!("/proc/{process}/net/{table}"));
                for port in listeners(&text.unwrap_or_default()) {
                    found.entry(port).or_insert(process);
                }
            }
        }
        found
    }

    /// The listening ports of a `/proc/net/tcp` table a normal program may
    /// open.
    pub(super) fn listeners(table: &str) -> Vec<u16> {
        table
            .lines()
            .skip(1)
            .filter_map(|line| {
                let mut words = line.split_whitespace().skip(1);
                let (address, _, state) = (words.next()?, words.next()?, words.next()?);
                let port = u16::from_str_radix(address.rsplit_once(':')?.1, 16).ok()?;
                (state == "0A" && port >= 1024).then_some(port)
            })
            .collect()
    }

    /// Every process started by `first`, or by one it started.
    fn below(first: u32) -> Vec<u32> {
        let parents: Vec<(u32, u32)> = std::fs::read_dir("/proc")
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| {
                let process: u32 = entry.file_name().to_str()?.parse().ok()?;
                let stat = std::fs::read_to_string(entry.path().join("stat")).ok()?;
                // The name, in brackets, may hold anything.
                let after = stat.rsplit_once(')')?.1;
                Some((process, after.split_whitespace().nth(1)?.parse().ok()?))
            })
            .collect();
        let mut found = vec![first];
        let mut at = 0;
        while at < found.len() {
            let parent = found[at];
            found.extend(
                parents
                    .iter()
                    .filter(|(_, of)| *of == parent)
                    .map(|(process, _)| *process),
            );
            at += 1;
        }
        found.split_off(1)
    }

    /// Moves into the network of `process` and passes on what comes over
    /// standard input and output, which are the connection.
    pub fn carry(process: u32, port: u16) -> std::io::Result<()> {
        let network = std::fs::File::open(format!("/proc/{process}/ns/net"))?;
        // SAFETY: plain system calls on descriptors that are open; the one
        // `ioctl` returns is new and owned here.
        unsafe {
            let owner = libc::ioctl(network.as_raw_fd(), NS_GET_USERNS);
            if owner < 0 {
                return Err(std::io::Error::last_os_error());
            }
            let owner = OwnedFd::from_raw_fd(owner);
            if libc::setns(owner.as_raw_fd(), libc::CLONE_NEWUSER) != 0
                || libc::setns(network.as_raw_fd(), libc::CLONE_NEWNET) != 0
            {
                return Err(std::io::Error::last_os_error());
            }
        }
        let inside = TcpStream::connect(("127.0.0.1", port))
            .or_else(|_| TcpStream::connect(("::1", port)))?;
        // SAFETY: standard input is the connection this process was given.
        let outside = unsafe { TcpStream::from_raw_fd(0) };
        let (mut from_inside, mut to_outside) = (inside.try_clone()?, outside.try_clone()?);
        let answers = std::thread::spawn(move || {
            let _ = std::io::copy(&mut from_inside, &mut to_outside);
            let _ = to_outside.shutdown(std::net::Shutdown::Write);
        });
        let (mut from_outside, mut to_inside) = (outside, inside);
        let _ = std::io::copy(&mut from_outside, &mut to_inside);
        let _ = to_inside.shutdown(std::net::Shutdown::Write);
        let _ = answers.join();
        Ok(())
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    #[test]
    fn listening_ports_are_read_from_the_table() {
        let table = "  sl  local_address rem_address   st tx_queue\n\
             0: 0100007F:144F 00000000:0000 0A 00000000:00000000\n\
             1: 0100007F:0050 00000000:0000 0A 00000000:00000000\n\
             2: 0100007F:1450 0100007F:9999 01 00000000:00000000\n\
             3: 00000000000000000000000000000000:0BB8 00000000000000000000000000000000:0000 0A 0\n";
        assert_eq!(super::linux::listeners(table), vec![0x144f, 3000]);
    }
}
