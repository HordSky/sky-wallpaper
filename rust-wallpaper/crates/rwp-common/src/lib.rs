//! Thư viện dùng chung của bộ nền động: định dạng file `.rwp`, cài đặt
//! (`settings.json`) và giao thức Named Pipe giữa `rwp-studio` và `rwp-player`.

pub mod format;
pub mod hotkey;
pub mod i18n;
pub mod ipc;
pub mod paths;
pub mod rwps;
pub mod settings;
pub mod skyvm;
pub mod v2;

pub use format::{
    align_up, bc1_size, FormatError, RwpHeader, DEFAULT_FPS, DEFAULT_HEIGHT, DEFAULT_WIDTH,
    HEADER_SIZE, MAGIC, SECTOR_SIZE, VERSION,
};
pub use ipc::{IpcCommand, IpcResponse, PauseReason, PlayerState, StatusInfo, PIPE_NAME};
pub use settings::{align4, AppSettings, CustomCodec, ResolutionPreset};
