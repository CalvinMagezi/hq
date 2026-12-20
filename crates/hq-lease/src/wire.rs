//! One request and one reply as a line each, on any pair of async byte streams (an iroh stream, a
//! loopback pipe in a test). The transport decides who may open a stream; this only reads and
//! writes, with caps, so a peer that sends too much or too little costs a deadline and no more.

use crate::{
    proto::{MAX_LINE, Reply, Request},
    voter::SharedVoter,
};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};

/// How long a stream gets to send its line, and to take the reply.
pub const IO_TIMEOUT: Duration = Duration::from_secs(5);

async fn read_line<R: AsyncRead + Unpin>(recv: R) -> std::io::Result<Vec<u8>> {
    let mut line = Vec::new();
    let read = BufReader::new(recv.take(MAX_LINE as u64 + 1))
        .read_until(b'\n', &mut line)
        .await?;
    if read == 0 || line.len() > MAX_LINE {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "no line, or one that is too long",
        ));
    }
    Ok(line)
}

fn timed_out() -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::TimedOut, "the lease stream timed out")
}

/// Answers the one request on a stream from `voter`.
pub async fn serve_stream<R, W>(voter: &SharedVoter, recv: R, mut send: W) -> std::io::Result<()>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let line = tokio::time::timeout(IO_TIMEOUT, read_line(recv))
        .await
        .map_err(|_| timed_out())??;
    let req: Request = serde_json::from_slice(&line)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    let mut out = serde_json::to_vec(&voter.handle(&req)).map_err(std::io::Error::other)?;
    out.push(b'\n');
    tokio::time::timeout(IO_TIMEOUT, async {
        send.write_all(&out).await?;
        send.flush().await
    })
    .await
    .map_err(|_| timed_out())?
}

/// Sends `req` on a stream and reads the reply.
pub async fn ask_stream<R, W>(req: &Request, recv: R, mut send: W) -> std::io::Result<Reply>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let mut out = serde_json::to_vec(req).map_err(std::io::Error::other)?;
    out.push(b'\n');
    tokio::time::timeout(IO_TIMEOUT, async {
        send.write_all(&out).await?;
        send.flush().await
    })
    .await
    .map_err(|_| timed_out())??;
    let line = tokio::time::timeout(IO_TIMEOUT, read_line(recv))
        .await
        .map_err(|_| timed_out())??;
    serde_json::from_slice(&line)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{store::FileStore, voter::VoterState};

    fn voter() -> (SharedVoter, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let v = SharedVoter::open(FileStore::new(dir.path().join("v.json")), || 1_000).unwrap();
        (v, dir)
    }

    #[tokio::test]
    async fn a_request_over_a_pipe_gets_the_voters_answer() {
        let (voter, _dir) = voter();
        let (client_end, server_end) = tokio::io::duplex(4096);
        let (c_recv, c_send) = tokio::io::split(client_end);
        let (s_recv, s_send) = tokio::io::split(server_end);
        let req = Request::Acquire {
            term: 1,
            node: "mac".into(),
        };
        let (reply, served) = tokio::join!(
            ask_stream(&req, c_recv, c_send),
            serve_stream(&voter, s_recv, s_send)
        );
        served.unwrap();
        assert!(matches!(reply.unwrap(), Reply::Granted { term: 1, .. }));
        assert_eq!(voter.state().holder.as_deref(), Some("mac"));
    }

    #[tokio::test]
    async fn a_line_that_never_ends_is_refused_without_a_vote() {
        let (voter, _dir) = voter();
        let big = vec![b'a'; MAX_LINE * 4];
        let err = serve_stream(&voter, &big[..], Vec::new())
            .await
            .unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidData);
        assert_eq!(voter.state(), VoterState::default());
    }

    #[tokio::test]
    async fn a_line_that_is_not_a_request_is_refused() {
        let (voter, _dir) = voter();
        let err = serve_stream(&voter, &b"{\"op\":\"vote\"}\n"[..], Vec::new())
            .await
            .unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidData);
    }

    #[tokio::test(start_paused = true)]
    async fn a_peer_that_sends_nothing_costs_one_deadline() {
        let (voter, _dir) = voter();
        let (client_end, server_end) = tokio::io::duplex(64);
        let (s_recv, s_send) = tokio::io::split(server_end);
        let err = serve_stream(&voter, s_recv, s_send).await.unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::TimedOut);
        drop(client_end);
    }
}
