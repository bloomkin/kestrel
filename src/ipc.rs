use crate::protocol::{Request, Response};
use std::{
    fs, io,
    os::unix::fs::{FileTypeExt, PermissionsExt, chown},
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{UnixListener, UnixStream},
    sync::{mpsc, oneshot},
    time::timeout,
};

// macOS local administrators. The parent directory is writable only by root.
const ADMIN: u32 = 80;
pub struct Socket {
    path: PathBuf,
    listener: UnixListener,
}

impl Socket {
    // The state directory's exclusive lock is held for the socket's lifetime.
    pub fn bind(path: &Path) -> io::Result<Self> {
        if path
            .symlink_metadata()
            .is_ok_and(|m| m.file_type().is_socket())
        {
            fs::remove_file(path)?;
        }
        let listener = UnixListener::bind(path)?;
        let socket = Self {
            path: path.to_owned(),
            listener,
        };
        chown(path, Some(0), Some(ADMIN))?;
        fs::set_permissions(path, fs::Permissions::from_mode(0o660))?;
        Ok(socket)
    }

    pub async fn serve(&self, tx: mpsc::Sender<Call>) -> io::Result<()> {
        let limit = std::sync::Arc::new(tokio::sync::Semaphore::new(32));
        loop {
            let permit = limit.clone().acquire_owned().await.unwrap();
            let (stream, _) = self.listener.accept().await?;
            let tx = tx.clone();
            tokio::spawn(async move {
                let _permit = permit;
                let _ = timeout(Duration::from_secs(5), handle(stream, tx)).await;
            });
        }
    }
}

impl Drop for Socket {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

pub type Call = (Request, oneshot::Sender<Response>);

async fn handle(mut stream: UnixStream, tx: mpsc::Sender<Call>) -> io::Result<()> {
    let mut line = Vec::new();
    BufReader::new((&mut stream).take(4096))
        .read_until(b'\n', &mut line)
        .await?;
    if !line.ends_with(b"\n") {
        return Ok(());
    }
    let request = serde_json::from_slice(&line)?;
    let (reply, rx) = oneshot::channel();
    tx.send((request, reply))
        .await
        .map_err(|_| io::ErrorKind::BrokenPipe)?;
    let mut bytes = serde_json::to_vec(&rx.await.map_err(|_| io::ErrorKind::BrokenPipe)?)?;
    bytes.push(b'\n');
    stream.write_all(&bytes).await
}

#[tokio::test]
async fn socket_protocol_handles_bounded_requests_and_replies() {
    let (mut client, server) = UnixStream::pair().unwrap();
    let (tx, mut rx) = mpsc::channel(1);
    let task = tokio::spawn(handle(server, tx));
    client
        .write_all(b"{\"command\":\"devices\",\"tailnet\":\"Work\"}\n")
        .await
        .unwrap();
    let (request, reply) = rx.recv().await.unwrap();
    assert!(matches!(request,Request::Devices{tailnet:Some(name)} if name=="Work"));
    reply.send(Response::Devices(vec![])).unwrap();
    let mut line = String::new();
    client.read_to_string(&mut line).await.unwrap();
    task.await.unwrap().unwrap();
    assert!(
        matches!(serde_json::from_str::<Response>(&line),Ok(Response::Devices(d)) if d.is_empty())
    );
    let (mut client, server) = UnixStream::pair().unwrap();
    let (tx, mut rx) = mpsc::channel(1);
    client.write_all(&[b'x'; 4096]).await.unwrap();
    handle(server, tx).await.unwrap();
    assert!(rx.recv().await.is_none());
}
