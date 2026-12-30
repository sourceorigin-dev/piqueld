//! Unix sockets in directories whose path may be of any length.
use rustix::fs::{Mode, OFlags};
use std::{
    ffi::{OsStr, OsString},
    io,
    os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd},
    path::{Path, PathBuf},
};
use tokio::net::{UnixListener, UnixStream};

/// A Unix socket in an existing directory, which it holds open.
pub struct UnixSocket {
    /// The socket's directory.
    directory: OwnedFd,
    /// The socket's file name.
    name: OsString,
    /// The path given to the kernel.
    address: PathBuf,
}

impl UnixSocket {
    /// Bytes a socket address holds, its terminating NUL included.
    const ADDRESS_BYTES: usize = 108;

    /// Whether a socket address holds the whole of `path`.
    #[must_use]
    pub fn fits(path: &Path) -> bool {
        path.as_os_str().len() < Self::ADDRESS_BYTES
    }

    /// The socket at the absolute `path`, whether or not it exists yet. Its
    /// directory's path may be of any length.
    ///
    /// # Errors
    /// Fails when `path` names no file, or its directory can't be opened.
    pub fn at(path: &Path) -> io::Result<Self> {
        let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "the socket's path names no file",
            ));
        };
        let directory = rustix::fs::open(
            parent,
            OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
        )?;
        let address = if Self::fits(path) {
            path.to_owned()
        } else {
            Path::new("/proc/self/fd")
                .join(directory.as_raw_fd().to_string())
                .join(name)
        };
        Ok(Self {
            directory,
            name: name.to_owned(),
            address,
        })
    }

    /// Creates the socket and listens on it.
    ///
    /// # Errors
    /// Fails as binding a listener does, such as when the socket exists.
    ///
    /// # Panics
    /// Panics outside a Tokio runtime with IO enabled.
    pub fn bind(&self) -> io::Result<UnixListener> {
        UnixListener::bind(&self.address)
    }

    /// Runs `bind`, which creates a socket, under a umask that lets only the
    /// daemon's user connect to it, then restores the previous umask.
    ///
    /// The umask is the whole process's, so files other threads create
    /// meanwhile get it too: `bind` should do nothing but bind.
    ///
    /// # Errors
    /// Returns `bind`'s error.
    pub fn bind_private(
        bind: impl FnOnce() -> io::Result<UnixListener>,
    ) -> io::Result<UnixListener> {
        let previous = rustix::process::umask(Mode::RWXG | Mode::RWXO);
        let bound = bind();
        rustix::process::umask(previous);
        bound
    }

    /// Connects to the socket.
    ///
    /// # Errors
    /// Fails as connecting a stream does, such as when nothing listens.
    pub async fn connect(&self) -> io::Result<UnixStream> {
        UnixStream::connect(&self.address).await
    }

    /// The socket's directory.
    #[must_use]
    pub fn directory(&self) -> BorrowedFd<'_> {
        self.directory.as_fd()
    }

    /// The socket's file name.
    #[must_use]
    pub fn name(&self) -> &OsStr {
        &self.name
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn sockets_with_paths_too_long_for_an_address_bind_and_connect() {
        let root = tempfile::tempdir().expect("the temp dir is created");
        let directory = root.path().join("d".repeat(120));
        std::fs::create_dir(&directory).expect("the directory is created");
        let path = directory.join("api.sock");
        UnixListener::bind(&path).expect_err("the path is too long to bind directly");
        let _listener = UnixSocket::at(&path)
            .and_then(|socket| socket.bind())
            .expect("the listener binds");
        assert!(path.exists());
        UnixSocket::at(&path)
            .expect("the directory opens")
            .connect()
            .await
            .expect("the stream connects");
    }
}
