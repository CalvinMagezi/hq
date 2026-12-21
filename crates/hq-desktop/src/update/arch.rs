use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

const MH_MAGIC_64: u32 = 0xfeed_facf;
const MH_EXECUTE: u32 = 2;
const FAT_MAGIC: u32 = 0xcafe_babe;
const FAT_MAGIC_64: u32 = 0xcafe_babf;
const CPU_TYPE_ARM64: u32 = 0x0100_000c;
const CPU_TYPE_X86_64: u32 = 0x0100_0007;
const MACH_HEADER_64_SIZE: u64 = 32;
const FAT_ARCH_SIZE: u64 = 20;
const FAT_ARCH_64_SIZE: u64 = 32;
const MAX_FAT_ARCHES: u32 = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arch {
    Aarch64,
    X86_64,
}

impl Arch {
    pub(super) fn current() -> Self {
        Self::for_target(cfg!(target_arch = "x86_64"), translated())
    }

    fn for_target(intel: bool, translated: bool) -> Self {
        if intel && !translated {
            Self::X86_64
        } else {
            Self::Aarch64
        }
    }

    pub(super) fn channel(self) -> &'static str {
        match self {
            Self::Aarch64 => "desktop-channel.json",
            Self::X86_64 => "desktop-channel-x86_64.json",
        }
    }

    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Aarch64 => "aarch64",
            Self::X86_64 => "x86_64",
        }
    }

    fn cpu_type(self) -> u32 {
        match self {
            Self::Aarch64 => CPU_TYPE_ARM64,
            Self::X86_64 => CPU_TYPE_X86_64,
        }
    }

    pub(super) fn check(self, path: &Path) -> Result<(), String> {
        let check = || {
            let mut file = File::open(path)?;
            let len = file.metadata()?.len();
            has_executable(&mut file, len, self.cpu_type())
        };
        let expected = self.name();
        match check() {
            Ok(true) => Ok(()),
            Ok(false) => Err(format!(
                "{} has no {expected} Mach-O executable slice",
                path.display()
            )),
            Err(e) => Err(format!(
                "cannot check {} for a {expected} Mach-O executable: {e}",
                path.display()
            )),
        }
    }
}

#[cfg(all(target_os = "macos", target_arch = "x86_64"))]
fn translated() -> bool {
    let mut flag: libc::c_int = 0;
    let mut size = std::mem::size_of_val(&flag);
    // SAFETY: The name is NUL-terminated and size describes the writable flag.
    let ret = unsafe {
        libc::sysctlbyname(
            c"sysctl.proc_translated".as_ptr(),
            (&raw mut flag).cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    ret == 0 && size == std::mem::size_of_val(&flag) && flag == 1
}

#[cfg(not(all(target_os = "macos", target_arch = "x86_64")))]
fn translated() -> bool {
    false
}

fn read_bytes<const N: usize>(file: &mut File) -> io::Result<[u8; N]> {
    let mut bytes = [0; N];
    file.read_exact(&mut bytes)?;
    Ok(bytes)
}

fn has_executable(file: &mut File, len: u64, cpu: u32) -> io::Result<bool> {
    let magic = read_bytes(file)?;
    if u32::from_le_bytes(magic) == MH_MAGIC_64 {
        return Ok(len >= MACH_HEADER_64_SIZE && executable_header(file, magic, cpu)?);
    }
    let big_endian = matches!(u32::from_be_bytes(magic), FAT_MAGIC | FAT_MAGIC_64);
    let word = if big_endian {
        u32::from_be_bytes
    } else {
        u32::from_le_bytes
    };
    let fat64 = match word(magic) {
        FAT_MAGIC => false,
        FAT_MAGIC_64 => true,
        _ => return Ok(false),
    };
    let count = word(read_bytes(file)?);
    if count == 0 || count > MAX_FAT_ARCHES {
        return Ok(false);
    }
    let entry_size = if fat64 {
        FAT_ARCH_64_SIZE
    } else {
        FAT_ARCH_SIZE
    };
    let table_start = file.stream_position()?;
    let table_end = table_start + u64::from(count) * entry_size;
    for slot in 0..u64::from(count) {
        file.seek(SeekFrom::Start(table_start + slot * entry_size))?;
        if word(read_bytes(file)?) != cpu {
            continue;
        }
        let _subtype = read_bytes::<4>(file)?;
        let wide = if big_endian {
            u64::from_be_bytes
        } else {
            u64::from_le_bytes
        };
        let (offset, size) = if fat64 {
            (wide(read_bytes(file)?), wide(read_bytes(file)?))
        } else {
            (
                u64::from(word(read_bytes(file)?)),
                u64::from(word(read_bytes(file)?)),
            )
        };
        if offset < table_end || size < MACH_HEADER_64_SIZE || size > len.saturating_sub(offset) {
            continue;
        }
        file.seek(SeekFrom::Start(offset))?;
        let slice_magic = read_bytes(file)?;
        if executable_header(file, slice_magic, cpu)? {
            return Ok(true);
        }
    }
    Ok(false)
}

fn executable_header(file: &mut File, magic: [u8; 4], cpu: u32) -> io::Result<bool> {
    if u32::from_le_bytes(magic) != MH_MAGIC_64 || u32::from_le_bytes(read_bytes(file)?) != cpu {
        return Ok(false);
    }
    let _subtype = read_bytes::<4>(file)?;
    Ok(u32::from_le_bytes(read_bytes(file)?) == MH_EXECUTE)
}

#[cfg(test)]
pub(super) const TEST_ARCH: Arch = Arch::X86_64;

#[cfg(test)]
pub(super) fn thin_header(arch: Arch) -> Vec<u8> {
    thin_header_with_filetype(arch, MH_EXECUTE)
}

#[cfg(test)]
fn thin_header_with_filetype(arch: Arch, filetype: u32) -> Vec<u8> {
    let mut header = Vec::from(MH_MAGIC_64.to_le_bytes());
    header.extend(arch.cpu_type().to_le_bytes());
    header.extend(0u32.to_le_bytes());
    header.extend(filetype.to_le_bytes());
    header.resize(MACH_HEADER_64_SIZE as usize, 0);
    header
}

#[cfg(test)]
mod tests {
    use super::*;

    const MH_DYLIB: u32 = 6;

    #[test]
    fn rosetta_selects_the_native_channel() {
        assert_eq!(
            Arch::for_target(false, false).channel(),
            "desktop-channel.json"
        );
        assert_eq!(
            Arch::for_target(true, true).channel(),
            "desktop-channel.json"
        );
        assert_eq!(
            Arch::for_target(true, false).channel(),
            "desktop-channel-x86_64.json"
        );
    }

    #[test]
    fn thin_headers_must_match_the_machine() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("hq");
        for (arch, wrong) in [(Arch::Aarch64, Arch::X86_64), (Arch::X86_64, Arch::Aarch64)] {
            std::fs::write(&file, thin_header(arch)).unwrap();
            assert!(arch.check(&file).is_ok());
            assert!(wrong.check(&file).unwrap_err().contains(wrong.name()));
        }
        std::fs::write(&file, MH_MAGIC_64.to_le_bytes()).unwrap();
        assert!(TEST_ARCH.check(&file).is_err());
    }

    #[test]
    fn a_thin_library_is_not_an_executable() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("hq");
        std::fs::write(&file, thin_header_with_filetype(TEST_ARCH, MH_DYLIB)).unwrap();
        assert!(
            TEST_ARCH
                .check(&file)
                .unwrap_err()
                .contains("Mach-O executable")
        );
    }

    #[test]
    fn a_fat_header_has_to_point_at_a_matching_executable_slice() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("app");
        let slice_offset = 4096u32;
        let mut fat = Vec::from(FAT_MAGIC.to_be_bytes());
        for field in [
            1,
            CPU_TYPE_X86_64,
            0,
            slice_offset,
            MACH_HEADER_64_SIZE as u32,
            12,
        ] {
            fat.extend(field.to_be_bytes());
        }
        fat.resize(slice_offset as usize, 0);
        std::fs::write(&file, [&fat[..], &thin_header(Arch::Aarch64)].concat()).unwrap();
        assert!(Arch::X86_64.check(&file).is_err());
        let library = thin_header_with_filetype(Arch::X86_64, MH_DYLIB);
        std::fs::write(&file, [&fat[..], &library].concat()).unwrap();
        assert!(
            Arch::X86_64
                .check(&file)
                .unwrap_err()
                .contains("Mach-O executable")
        );
        std::fs::write(&file, [&fat[..], &thin_header(Arch::X86_64)].concat()).unwrap();
        assert!(Arch::X86_64.check(&file).is_ok());
        assert!(Arch::Aarch64.check(&file).is_err());
    }
}
