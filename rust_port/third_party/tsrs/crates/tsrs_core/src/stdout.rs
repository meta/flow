use std::io::Write;

// Go's os.Stdout parks the goroutine on EAGAIN until the fd is writable, so fmt.Fprint appears to block.
// Rust returns WouldBlock on a non-blocking stdout pipe; poll until writable and retry so output is not dropped.
/// Standard output for the command lines, which keeps all output when stdout is a non-blocking pipe.
#[derive(Debug)]
pub struct StdoutWriter(std::io::Stdout);

impl StdoutWriter {
    pub fn new() -> Self {
        Self(std::io::stdout())
    }
}

impl Default for StdoutWriter {
    fn default() -> Self {
        Self::new()
    }
}

impl Write for StdoutWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        #[cfg(unix)]
        {
            use std::io::ErrorKind;

            loop {
                match self.0.write(buf) {
                    Ok(n) => return Ok(n),
                    Err(ref e) if e.kind() == ErrorKind::Interrupted => {}
                    Err(ref e) if e.kind() == ErrorKind::WouldBlock => poll_out(&self.0)?,
                    Err(e) => return Err(e),
                }
            }
        }
        #[cfg(not(unix))]
        self.0.write(buf)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        #[cfg(unix)]
        {
            use std::io::ErrorKind;

            loop {
                match self.0.flush() {
                    Ok(()) => return Ok(()),
                    Err(ref e) if e.kind() == ErrorKind::Interrupted => {}
                    Err(ref e) if e.kind() == ErrorKind::WouldBlock => poll_out(&self.0)?,
                    Err(e) => return Err(e),
                }
            }
        }
        #[cfg(not(unix))]
        self.0.flush()
    }
}

#[cfg(unix)]
fn poll_out(fd: &impl std::os::fd::AsFd) -> std::io::Result<()> {
    use rustix::event::{PollFd, PollFlags, poll};

    let mut fds = [PollFd::new(fd, PollFlags::OUT)];
    loop {
        match poll(&mut fds, None) {
            Ok(_) => return Ok(()),
            Err(rustix::io::Errno::INTR) => {}
            Err(err) => return Err(err.into()),
        }
    }
}
