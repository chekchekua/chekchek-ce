//! The files a module reads: a container within limits, the encoding of a text

// surface: The encoding of a text file: windows-1251 (the default of the Ukrainian banks) or UTF-8
pub use engine::platform::encoding::FileEncoding;
// surface: Opens the container of `bytes` within `limits`: refused when it is not a ZIP or has more
// parts than allowed
pub use engine::platform::zip::read_zip;
// surface: The limits for one container
pub use engine::platform::zip::Limits;
// surface: Why a container is not read
pub use engine::platform::zip::ZipError;
// surface: An open container: its parts are read within the `Limits` it was opened with
pub use engine::platform::zip::ZipReader;
