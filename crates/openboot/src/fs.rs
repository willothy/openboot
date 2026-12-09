use alloc::boxed::Box;
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;

use uefi::boot::{self, OpenProtocolAttributes, OpenProtocolParams, ScopedProtocol};
use uefi::proto::ProtocolPointer;
use uefi::proto::media::file::{
    Directory, File, FileAttribute, FileInfo, FileMode, FileSystemVolumeLabel, RegularFile,
};
use uefi::proto::media::fs::SimpleFileSystem;
use uefi::{CString16, Handle};

/// Opens a protocol without exclusivity, like `HandleProtocol()`, so firmware
/// drivers keep their own bindings.
pub fn open_shared<P: ProtocolPointer + ?Sized>(handle: Handle) -> uefi::Result<ScopedProtocol<P>> {
    // SAFETY: GET_PROTOCOL does not take ownership; the handle stays valid for the
    // lifetime of boot services because we never uninstall these protocols.
    unsafe {
        boot::open_protocol::<P>(
            OpenProtocolParams {
                handle,
                agent: boot::image_handle(),
                controller: None,
            },
            OpenProtocolAttributes::GetProtocol,
        )
    }
}

pub struct DirEntry {
    pub name: String,
    pub is_dir: bool,
}

pub struct Volume {
    pub handle: Handle,
    pub label: String,
    root: Directory,
    _fs: ScopedProtocol<SimpleFileSystem>,
}

pub fn volumes() -> Vec<Volume> {
    boot::find_handles::<SimpleFileSystem>()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|h| Volume::open(h).ok())
        .collect()
}

fn path16(path: &str) -> Option<CString16> {
    let p = path.replace('/', "\\");
    CString16::try_from(p.as_str()).ok()
}

impl Volume {
    pub fn open(handle: Handle) -> uefi::Result<Self> {
        let mut fs = open_shared::<SimpleFileSystem>(handle)?;
        let mut root = fs.open_volume()?;
        let label = root
            .get_boxed_info::<FileSystemVolumeLabel>()
            .map(|l| l.volume_label().to_string())
            .unwrap_or_default();
        Ok(Self {
            handle,
            label,
            root,
            _fs: fs,
        })
    }

    pub fn open_file(&mut self, path: &str) -> Option<RegularFile> {
        let p = path16(path)?;
        self.root
            .open(&p, FileMode::Read, FileAttribute::empty())
            .ok()?
            .into_regular_file()
    }

    pub fn exists(&mut self, path: &str) -> bool {
        path16(path).is_some_and(|p| {
            self.root
                .open(&p, FileMode::Read, FileAttribute::empty())
                .is_ok()
        })
    }

    /// Renames a file in place; `new_name` is a name, not a path.
    pub fn rename(&mut self, path: &str, new_name: &str) -> uefi::Result<()> {
        let invalid = || uefi::Error::from(uefi::Status::INVALID_PARAMETER);
        let p = path16(path).ok_or_else(invalid)?;
        let name = CString16::try_from(new_name).map_err(|_| invalid())?;
        let mut f = self
            .root
            .open(&p, FileMode::ReadWrite, FileAttribute::empty())?;
        let info = f.get_boxed_info::<FileInfo>()?;
        let mut storage = vec![0u8; 128 + 2 * new_name.len()];
        let renamed = FileInfo::new(
            &mut storage,
            info.file_size(),
            info.physical_size(),
            *info.create_time(),
            *info.last_access_time(),
            *info.modification_time(),
            info.attribute(),
            &name,
        )
        .map_err(|_| invalid())?;
        f.set_info(renamed)?;
        f.flush()
    }

    pub fn file_size(&mut self, path: &str) -> Option<u64> {
        let mut f = self.open_file(path)?;
        f.get_boxed_info::<FileInfo>().ok().map(|i| i.file_size())
    }

    /// Reads up to `limit` bytes from the start of a file.
    pub fn read_head(&mut self, path: &str, limit: usize) -> Option<Vec<u8>> {
        let mut f = self.open_file(path)?;
        let mut buf = vec![0u8; limit];
        let n = f.read(&mut buf).ok()?;
        buf.truncate(n);
        Some(buf)
    }

    pub fn read_at(&mut self, path: &str, offset: u64, len: usize) -> Option<Vec<u8>> {
        let mut f = self.open_file(path)?;
        f.set_position(offset).ok()?;
        let mut buf = vec![0u8; len];
        let mut done = 0;
        while done < len {
            let n = f.read(&mut buf[done..]).ok()?;
            if n == 0 {
                break;
            }
            done += n;
        }
        buf.truncate(done);
        Some(buf)
    }

    /// Reads a whole file, calling `progress(done, total)` between chunks.
    pub fn read_all(&mut self, path: &str, mut progress: impl FnMut(u64, u64)) -> Option<Vec<u8>> {
        const CHUNK: usize = 1 << 20;
        let mut f = self.open_file(path)?;
        let total = f.get_boxed_info::<FileInfo>().ok()?.file_size();
        let mut buf = vec![0u8; total as usize];
        let mut done = 0usize;
        progress(0, total);
        while done < buf.len() {
            let end = (done + CHUNK).min(buf.len());
            let n = f.read(&mut buf[done..end]).ok()?;
            if n == 0 {
                break;
            }
            done += n;
            progress(done as u64, total);
        }
        buf.truncate(done);
        Some(buf)
    }

    pub fn read_string(&mut self, path: &str, limit: usize) -> Option<String> {
        let bytes = self.read_head(path, limit)?;
        Some(String::from_utf8_lossy(&bytes).into_owned())
    }

    pub fn list(&mut self, path: &str) -> Vec<DirEntry> {
        let Some(p) = path16(path) else {
            return Vec::new();
        };
        let dir = if path == "\\" || path.is_empty() {
            self.root.open(
                &CString16::try_from(".").unwrap(),
                FileMode::Read,
                FileAttribute::empty(),
            )
        } else {
            self.root.open(&p, FileMode::Read, FileAttribute::empty())
        };
        let Some(mut dir) = dir.ok().and_then(|f| f.into_directory()) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        while let Ok(Some(info)) = dir.read_entry_boxed() {
            let info: Box<FileInfo> = info;
            let name = info.file_name().to_string();
            if name == "." || name == ".." {
                continue;
            }
            out.push(DirEntry {
                name,
                is_dir: info.is_directory(),
            });
        }
        out.sort_by_key(|a| a.name.to_ascii_lowercase());
        out
    }
}

pub fn join(dir: &str, name: &str) -> String {
    let dir = dir.trim_end_matches('\\');
    alloc::format!("{dir}\\{name}")
}

pub fn file_name(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

pub fn parent(path: &str) -> &str {
    match path.rfind('\\') {
        Some(0) => "\\",
        Some(i) => &path[..i],
        None => "\\",
    }
}
