//! Keep a palette's claim until its Wayland surface is gone.
use rustix::net::{SocketAddrUnix, getpeername};
use std::{
    env,
    ffi::OsStr,
    fs::{self, File, OpenOptions, TryLockError},
    io,
    os::unix::{
        ffi::OsStrExt,
        fs::{FileTypeExt, MetadataExt, OpenOptionsExt},
    },
    path::Path,
};
use wayland_client::Connection;

pub enum Claim {
    Held { _lock: File },
    AlreadyOpen,
    Unidentified,
}

pub fn claim(conn: &Connection) -> io::Result<Claim> {
    // Use the bound peer, so aliases of one socket share a lock and other
    // sessions in the same runtime directory do not.
    let Some(peer) = getpeername(conn.backend().poll_fd())? else {
        return Ok(Claim::Unidentified);
    };
    let Ok(peer) = SocketAddrUnix::try_from(peer) else {
        return Ok(Claim::Unidentified);
    };
    let Some(path) = peer.path() else {
        // An inherited socket pair may have no address identifying its session.
        return Ok(Claim::Unidentified);
    };
    let path = Path::new(OsStr::from_bytes(path.to_bytes()));
    if !path.is_absolute() {
        return Ok(Claim::Unidentified);
    }
    let Ok(socket) = fs::canonicalize(path) else {
        return Ok(Claim::Unidentified);
    };
    let identity = socket.metadata()?;
    if !identity.file_type().is_socket() {
        return Ok(Claim::Unidentified);
    }
    let parent = socket
        .parent()
        .ok_or_else(|| io::Error::other("Wayland socket has no parent"))?;
    let runtime = if parent.metadata()?.mode() & 0o077 == 0 {
        parent.to_path_buf()
    } else if let Some(runtime) = env::var_os("XDG_RUNTIME_DIR") {
        runtime.into()
    } else {
        return Ok(Claim::Unidentified);
    };
    let directory = runtime.metadata()?;
    if !runtime.is_absolute() || !directory.is_dir() || directory.mode() & 0o077 != 0 {
        return Ok(Claim::Unidentified);
    }
    let path = runtime.join(format!(
        "cue-palette-{:x}-{:x}.lock",
        identity.dev(),
        identity.ino()
    ));
    let lock = OpenOptions::new()
        .write(true)
        .create(true)
        .mode(0o600)
        .custom_flags((rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK).bits() as i32)
        .open(path)?;
    let file = lock.metadata()?;
    if !file.is_file()
        || file.nlink() != 1
        || file.uid() != directory.uid()
        || file.mode() & 0o077 != 0
    {
        return Err(io::Error::other("invalid Cue session lock file"));
    }
    // Keep the empty file in place. Unlinking a locked inode would let a
    // simultaneous launcher acquire a different inode at the same path.
    match lock.try_lock() {
        Ok(()) => Ok(Claim::Held { _lock: lock }),
        Err(TryLockError::WouldBlock) => Ok(Claim::AlreadyOpen),
        Err(TryLockError::Error(error)) => Err(error),
    }
}
