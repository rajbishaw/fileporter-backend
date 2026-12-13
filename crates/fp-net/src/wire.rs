//! Wire protocol: length-prefixed postcard frames inside TLS.
//!
//! A connection starts with `Hello` from the connecting side, answered by
//! `Hello` or `Reject`. What follows depends on `Purpose`:
//! - Probe: nothing (used by manual add).
//! - Pair: each side sends `PairDecision` once its user has compared codes.
//! - Transfer: `Offer` → `OfferReply` → `Plan` → per file `FileStart`,
//!   `Chunk`*, `FileEnd` (or `FileFailed`) → `AllSent` → `Done`. Either side
//!   may send `Cancel` (or `Reject` on an error) at any time.
//!
//! Versions: the connecting side sends its highest version; the other side
//! answers with the lower of the two. A version 1 build refuses anything
//! but 1, so on that refusal the connecting side tries again with 1.
//! Protocol 2 adds, on transfer connections only:
//! - `Ping` from both sides every 5 s (any frame counts as a sign of life;
//!   20 s of silence ends the connection);
//! - `Resume` instead of `Offer` to continue an interrupted transfer:
//!   `Resume` → `ResumeState` → per remaining file `FileStart` or
//!   `FileResume` (continue at an offset) → ... as above;
//! - `Forget` instead of `Offer`: an interrupted transfer was cancelled;
//! - `ResumeRequest` instead of `Offer` (receiver to sender): please resume
//!   now; answered with `OfferReply { accept: true }` or `Reject`.
//!
//! Protocol 3 adds:
//! - `OfferPart` before `Offer`: an offer too big for one frame (tens of
//!   thousands of files) is sent in parts; the receiver joins them. A peer
//!   older than 3 can't take such an offer, so the sender stops with "update
//!   the other computer" instead of sending a frame it would refuse.
//! - `FileProblem`: the sender couldn't send a file as offered (it changed
//!   while being sent, it's open in another app, ...). Sent instead of
//!   `FileFailed`, or in place of `FileEnd` part-way through a file; the
//!   receiver drops that file and carries on with the rest.
//!
//! New messages are only ever appended to `Msg`, so older variants keep
//! their encoding.

use fp_core::dto::Os;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// File data chunk size.
pub const CHUNK: usize = 256 * 1024;
/// Largest frame accepted (a chunk plus framing; offers are bounded too).
pub const MAX_FRAME: usize = 8 * 1024 * 1024;
/// Target size of one part of a split offer (well under [`MAX_FRAME`]).
pub const OFFER_PART_BYTES: usize = 2 * 1024 * 1024;
/// Most offer data (all parts together) a receiver accepts.
pub const MAX_OFFER_BYTES: usize = 128 * 1024 * 1024;
/// First protocol version that understands `OfferPart` and `FileProblem`.
pub const PROTOCOL_PARTS: u32 = 3;

/// Where an interrupted file can continue: the receiver has `offset` bytes
/// of file `id`, and `blake3` is the hash of exactly those bytes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResumePoint {
    pub id: u32,
    pub offset: u64,
    pub blake3: [u8; 32],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Purpose {
    Probe,
    Pair,
    Transfer,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Hello {
    pub protocol: u32,
    pub name: String,
    pub os: Os,
    pub os_version: Option<String>,
    /// Port this device listens on, so the other side can connect back.
    pub port: u16,
    pub purpose: Purpose,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WireItem {
    pub name: String,
    pub is_folder: bool,
    pub file_count: u32,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WireFile {
    pub id: u32,
    /// '/'-separated path inside the transfer, e.g. "Design assets/logo.svg".
    pub rel_path: String,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Offer {
    pub transfer_id: String,
    pub title: String,
    pub items: Vec<WireItem>,
    pub files: Vec<WireFile>,
}

/// Why the sender couldn't send a file as offered (protocol 3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum FileProblem {
    /// It changed (size or content) after it was offered or while it was
    /// being sent.
    Changed,
    /// It's open in another app that doesn't let others read it.
    Locked,
    /// It was moved or deleted.
    Missing,
    /// Any other read error.
    Unreadable,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Msg {
    Hello(Hello),
    /// Refusal or error, with an `E_*` code and a user-facing message.
    Reject {
        code: String,
        message: String,
    },
    PairDecision {
        accept: bool,
    },
    Offer(Offer),
    OfferReply {
        accept: bool,
    },
    /// Files the receiver doesn't want (skipped on conflict).
    Plan {
        skip: Vec<u32>,
    },
    FileStart {
        id: u32,
    },
    Chunk(Vec<u8>),
    FileEnd {
        blake3: [u8; 32],
    },
    /// The sender couldn't read this file (deleted, locked, ...).
    FileFailed {
        id: u32,
    },
    AllSent,
    /// Files that failed verification on the receiver.
    Done {
        failed: Vec<u32>,
    },
    Cancel,
    // ---- protocol 2 (append only) ----
    /// Sign of life; dropped by the reader.
    Ping,
    /// Sender, instead of `Offer`: continue this interrupted transfer.
    Resume {
        transfer_id: String,
    },
    /// Receiver's answer to `Resume`: files skipped by the plan, files
    /// already in place, and the partial file it kept (if any).
    ResumeState {
        skip: Vec<u32>,
        done: Vec<u32>,
        current: Option<ResumePoint>,
    },
    /// Continue file `id` from `offset` (the receiver's hash matched).
    FileResume {
        id: u32,
        offset: u64,
    },
    /// Either side, instead of `Offer`: this interrupted transfer was
    /// cancelled; delete its partial data.
    Forget {
        transfer_id: String,
    },
    /// Receiver, instead of `Offer`: please resume this transfer now.
    ResumeRequest {
        transfer_id: String,
    },
    // ---- protocol 3 (append only) ----
    /// Sender: more items and files of the `Offer` that follows.
    OfferPart {
        items: Vec<WireItem>,
        files: Vec<WireFile>,
    },
    /// Sender: file `id` can't be sent as offered; the receiver drops it
    /// (including any part already received) and carries on.
    FileProblem {
        id: u32,
        problem: FileProblem,
    },
}

/// Bytes `v` takes in postcard, if it can be encoded.
pub fn encoded_len<T: Serialize>(v: &T) -> Option<usize> {
    postcard::experimental::serialized_size(v).ok()
}

/// Split an offer into `OfferPart` messages followed by the final `Offer`,
/// each about `budget` bytes at most. A small offer comes back as just the
/// `Offer`.
pub fn split_offer(offer: Offer, budget: usize) -> Vec<Msg> {
    fn chunks<T: Serialize>(all: Vec<T>, budget: usize) -> Vec<Vec<T>> {
        let mut out = vec![Vec::new()];
        let mut used = 0;
        for v in all {
            // Varint length prefixes add a few bytes per entry.
            let n = encoded_len(&v).unwrap_or(budget) + 8;
            if used + n > budget && !out.last().is_some_and(Vec::is_empty) {
                out.push(Vec::new());
                used = 0;
            }
            used += n;
            out.last_mut().expect("never empty").push(v);
        }
        out
    }
    let Offer {
        transfer_id,
        title,
        items,
        files,
    } = offer;
    let mut item_parts = chunks(items, budget);
    let mut file_parts = chunks(files, budget);
    let last_items = item_parts.pop().unwrap_or_default();
    let last_files = file_parts.pop().unwrap_or_default();
    let mut msgs: Vec<Msg> = item_parts
        .into_iter()
        .map(|items| Msg::OfferPart {
            items,
            files: Vec::new(),
        })
        .collect();
    msgs.extend(file_parts.into_iter().map(|files| Msg::OfferPart {
        items: Vec::new(),
        files,
    }));
    msgs.push(Msg::Offer(Offer {
        transfer_id,
        title,
        items: last_items,
        files: last_files,
    }));
    msgs
}

#[derive(Debug, thiserror::Error)]
pub enum WireError {
    #[error("connection error: {0}")]
    Io(#[from] std::io::Error),
    #[error("frame too large: {0} bytes")]
    TooLarge(usize),
    #[error("malformed message: {0}")]
    Decode(#[from] postcard::Error),
    #[error("nothing heard from the other side")]
    Silent,
}

pub async fn write_msg<W: AsyncWrite + Unpin>(w: &mut W, msg: &Msg) -> Result<(), WireError> {
    let bytes = postcard::to_stdvec(msg)?;
    if bytes.len() > MAX_FRAME {
        return Err(WireError::TooLarge(bytes.len()));
    }
    w.write_all(&(bytes.len() as u32).to_be_bytes()).await?;
    w.write_all(&bytes).await?;
    w.flush().await?;
    Ok(())
}

pub async fn read_msg<R: AsyncRead + Unpin>(r: &mut R) -> Result<Msg, WireError> {
    let mut len = [0u8; 4];
    r.read_exact(&mut len).await?;
    let len = u32::from_be_bytes(len) as usize;
    if len > MAX_FRAME {
        return Err(WireError::TooLarge(len));
    }
    let mut buf = vec![0u8; len];
    r.read_exact(&mut buf).await?;
    Ok(postcard::from_bytes(&buf)?)
}

/// Read messages on a task of their own, so callers can wait for a message
/// and something else (a user decision, cancel) at the same time without
/// losing half-read frames. The channel ends after the first error.
pub fn spawn_reader<R: AsyncRead + Unpin + Send + 'static>(
    r: R,
) -> tokio::sync::mpsc::Receiver<Result<Msg, WireError>> {
    spawn_reader_with(r, None)
}

/// Like [`spawn_reader`], with a heartbeat: `Ping`s are swallowed, and if
/// nothing at all arrives for `silence` the channel ends with
/// [`WireError::Silent`].
pub fn spawn_reader_with<R: AsyncRead + Unpin + Send + 'static>(
    mut r: R,
    silence: Option<std::time::Duration>,
) -> tokio::sync::mpsc::Receiver<Result<Msg, WireError>> {
    let (tx, rx) = tokio::sync::mpsc::channel(32);
    tokio::spawn(async move {
        loop {
            let m = match silence {
                Some(d) => match tokio::time::timeout(d, read_msg(&mut r)).await {
                    Ok(m) => m,
                    Err(_) => Err(WireError::Silent),
                },
                None => read_msg(&mut r).await,
            };
            if matches!(m, Ok(Msg::Ping)) {
                continue;
            }
            let stop = m.is_err();
            if tx.send(m).await.is_err() || stop {
                break;
            }
        }
    });
    rx
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Garbage, truncated and oversized frames are errors, never panics or
    /// huge allocations.
    #[tokio::test]
    async fn hostile_frames_are_rejected() {
        // Simple deterministic PRNG so failures reproduce.
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for round in 0..2000 {
            let len = (next() % 300) as usize;
            let body: Vec<u8> = (0..len).map(|_| next() as u8).collect();
            let mut frame = (body.len() as u32).to_be_bytes().to_vec();
            frame.extend_from_slice(&body);
            if round % 3 == 0 {
                frame.truncate((next() as usize) % (frame.len() + 1)); // cut short
            }
            let _ = read_msg(&mut &frame[..]).await; // must not panic
        }
        // A length over the limit is refused before reading the body.
        let huge = ((MAX_FRAME as u32) + 1).to_be_bytes();
        assert!(read_msg(&mut &huge[..]).await.is_err());
        let max = u32::MAX.to_be_bytes();
        assert!(read_msg(&mut &max[..]).await.is_err());
        // Valid frames still round-trip after all that.
        let mut buf = Vec::new();
        write_msg(&mut buf, &Msg::Done { failed: vec![1, 2] })
            .await
            .unwrap();
        assert!(matches!(
            read_msg(&mut &buf[..]).await,
            Ok(Msg::Done { .. })
        ));
        // A valid frame with bytes flipped is an error or a different, valid message.
        for i in 0..buf.len() {
            let mut b = buf.clone();
            b[i] ^= 0xFF;
            let _ = read_msg(&mut &b[..]).await;
        }
    }

    #[tokio::test]
    async fn round_trip_and_limits() {
        let (mut a, mut b) = tokio::io::duplex(1 << 20);
        let msgs = vec![
            Msg::Hello(Hello {
                protocol: 1,
                name: "Mac".into(),
                os: Os::Macos,
                os_version: None,
                port: 47800,
                purpose: Purpose::Pair,
            }),
            Msg::Chunk(vec![7u8; CHUNK]),
            Msg::FileEnd { blake3: [1; 32] },
            Msg::Done { failed: vec![3] },
            Msg::ResumeState {
                skip: vec![1],
                done: vec![0, 2],
                current: Some(ResumePoint {
                    id: 3,
                    offset: 1 << 40,
                    blake3: [9; 32],
                }),
            },
            Msg::FileResume { id: 3, offset: 7 },
        ];
        for m in &msgs {
            write_msg(&mut a, m).await.unwrap();
        }
        for m in &msgs {
            assert_eq!(&read_msg(&mut b).await.unwrap(), m);
        }
        // A hostile length prefix is refused before allocating.
        a.write_all(&(u32::MAX).to_be_bytes()).await.unwrap();
        assert!(matches!(
            read_msg(&mut b).await,
            Err(WireError::TooLarge(_))
        ));
    }
}

#[cfg(test)]
mod v2_tests {
    use super::*;
    use std::time::Duration;

    /// Version 1 messages keep their encoding: protocol 2 only appended.
    #[test]
    fn version_1_encodings_are_unchanged() {
        assert_eq!(postcard::to_stdvec(&Msg::Cancel).unwrap(), [12]);
        assert_eq!(postcard::to_stdvec(&Msg::AllSent).unwrap(), [10]);
        assert_eq!(
            postcard::to_stdvec(&Msg::FileStart { id: 5 }).unwrap(),
            [6, 5]
        );
        assert_eq!(postcard::to_stdvec(&Msg::Ping).unwrap(), [13]);
        // Protocol 3 appended after protocol 2's last message.
        assert_eq!(
            postcard::to_stdvec(&Msg::ResumeRequest {
                transfer_id: String::new()
            })
            .unwrap(),
            [18, 0]
        );
        assert_eq!(
            postcard::to_stdvec(&Msg::FileProblem {
                id: 1,
                problem: FileProblem::Locked
            })
            .unwrap(),
            [20, 1, 1]
        );
    }

    /// A 120,000-file offer (far over one frame) splits into parts that each
    /// fit, and joins back into the same offer.
    #[tokio::test]
    async fn huge_offers_split_into_frames_and_join_back() {
        let files: Vec<WireFile> = (0..120_000u32)
            .map(|i| WireFile {
                id: i,
                rel_path: format!(
                    "Photos/Holiday 2024 in the mountains/Day {}/IMG_{i:06}-a-fairly-long-name.jpeg",
                    i % 30
                ),
                size_bytes: 3_000_000 + u64::from(i),
            })
            .collect();
        let items = vec![WireItem {
            name: "Photos".into(),
            is_folder: true,
            file_count: 120_000,
            size_bytes: 1 << 40,
        }];
        let offer = Offer {
            transfer_id: "tx-big".into(),
            title: "Photos".into(),
            items: items.clone(),
            files: files.clone(),
        };
        assert!(encoded_len(&Msg::Offer(offer.clone())).unwrap() > MAX_FRAME);
        let msgs = split_offer(offer.clone(), OFFER_PART_BYTES);
        assert!(msgs.len() > 2, "{} parts", msgs.len());
        let (mut a, mut b) = tokio::io::duplex(1 << 20);
        let writer = tokio::spawn(async move {
            for m in &msgs {
                write_msg(&mut a, m).await.unwrap();
            }
        });
        let (mut got_items, mut got_files) = (Vec::new(), Vec::new());
        let last = loop {
            match read_msg(&mut b).await.unwrap() {
                Msg::OfferPart { items, files } => {
                    got_items.extend(items);
                    got_files.extend(files);
                }
                Msg::Offer(o) => break o,
                other => panic!("unexpected {other:?}"),
            }
        };
        writer.await.unwrap();
        got_items.extend(last.items);
        got_files.extend(last.files);
        assert_eq!(last.transfer_id, "tx-big");
        assert_eq!(got_items, items);
        assert_eq!(got_files, files);

        // A small offer stays one message.
        let small = Offer {
            files: files[..3].to_vec(),
            ..offer
        };
        assert_eq!(
            split_offer(small.clone(), OFFER_PART_BYTES),
            vec![Msg::Offer(small)]
        );
    }

    #[tokio::test]
    async fn pings_are_swallowed_and_silence_ends_the_reader() {
        let (mut a, b) = tokio::io::duplex(1 << 16);
        let mut rx = spawn_reader_with(b, Some(Duration::from_millis(200)));
        write_msg(&mut a, &Msg::Ping).await.unwrap();
        write_msg(&mut a, &Msg::AllSent).await.unwrap();
        assert!(matches!(rx.recv().await, Some(Ok(Msg::AllSent))));
        // Pings keep it alive past the silence limit.
        for _ in 0..4 {
            tokio::time::sleep(Duration::from_millis(100)).await;
            write_msg(&mut a, &Msg::Ping).await.unwrap();
        }
        write_msg(&mut a, &Msg::Cancel).await.unwrap();
        assert!(matches!(rx.recv().await, Some(Ok(Msg::Cancel))));
        // Then silence.
        assert!(matches!(rx.recv().await, Some(Err(WireError::Silent))));
        assert!(rx.recv().await.is_none());
    }
}
