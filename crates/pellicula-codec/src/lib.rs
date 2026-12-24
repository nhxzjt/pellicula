//! Turns a byte stream into video frames and back.
//!
//! [`StreamEncoder`] reads bytes and yields 1920x1080 luma frames.
//! [`StreamDecoder`] takes luma frames, in the order a video player would
//! show them, and writes the original bytes. Frames may be repeated, missing
//! or damaged within the limits of the stream's protection.
//!
//! Nothing here touches video files; frames are plain byte slices.

mod encode2;
mod leader;
mod loss2;
mod modem;
mod reader2;
mod salvage2;
mod seek2;
mod stream;

pub use modem::{FRAME_LEN, render};
pub use pellicula_format::{Layout, header2::Header2, layout2::Plan as Plan2};
pub use stream::{
    DecodeError, DecodeStats, EncodeError, EncodeParams, Gap, StreamDecoder, StreamEncoder,
    stream_id_of,
};

pub use encode2::{COPY_PARITY, Encode2Error, Encoder2, MAX_AGE_HEADER, Params2, age_header_len};
pub use leader::{
    CARD_HOLD, CARDS_SECONDS, FORMAT_CARD, MAX_CARD, READER_VERSION, description_frames,
    read_description,
};
pub use loss2::{LossMap, loss_map};
pub use reader2::{
    BodyAt, BodySource, FrameLost, Glimpse, Head, MemorySource, ReadStats, Reader2, ScanStats,
    StreamInfo, Tail, VideoSource, frame_version, glimpse, probe_head, probe_tail,
};
pub use salvage2::{Salvage2, SalvageStop};
pub use seek2::{Anchor, SeekSource, SeekStats, VideoAt};
