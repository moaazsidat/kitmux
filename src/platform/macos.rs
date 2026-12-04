//! Process details on macOS, from sysctl and libproc.
//!
//! Everything here answers "unknown" (None or empty) rather than failing: a
//! process can exit between two reads, and one unreadable process must never
//! stop a whole snapshot.

use std::ffi::CStr;
use std::mem;
use std::path::PathBuf;
use std::ptr;

use super::procargs::parse_procargs2;
use super::tty::ProcEntry;

const SZOMB: u32 = 5;
const PROC_PIDFDVNODEPATHINFO: libc::c_int = 2;

#[repr(C)]
struct ProcFileInfo {
    fi_openflags: u32,
    fi_status: u32,
    fi_offset: libc::off_t,
    fi_type: i32,
    fi_guardflags: u32,
}

#[repr(C)]
struct VnodeFdInfoWithPath {
    pfi: ProcFileInfo,
    pvip: libc::vnode_info_path,
}

fn bsd_info(pid: u32) -> Option<libc::proc_bsdinfo> {
    let mut info: libc::proc_bsdinfo = unsafe { mem::zeroed() };
    let size = mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
    // SAFETY: `info` is properly sized for PROC_PIDTBSDINFO.
    let ret = unsafe {
        libc::proc_pidinfo(
            pid as libc::c_int,
            libc::PROC_PIDTBSDINFO,
            0,
            (&mut info as *mut libc::proc_bsdinfo).cast(),
            size,
        )
    };
    if ret <= 0 || info.pbi_pid != pid {
        return None;
    }
    Some(info)
}

pub fn pids() -> Vec<u32> {
    // SAFETY: querying count with null buffer.
    let needed = unsafe { libc::proc_listallpids(ptr::null_mut(), 0) };
    if needed <= 0 {
        return Vec::new();
    }
    let capacity = (needed as usize) + 64;
    let mut buf: Vec<libc::pid_t> = vec![0; capacity];
    // SAFETY: `buf` has space for `capacity` pid_t values.
    let count = unsafe {
        libc::proc_listallpids(
            buf.as_mut_ptr().cast(),
            (capacity * mem::size_of::<libc::pid_t>()) as libc::c_int,
        )
    };
    if count <= 0 {
        return Vec::new();
    }
    buf.truncate(count as usize);
    buf.into_iter()
        .filter_map(|p| u32::try_from(p).ok())
        .filter(|&p| p > 0)
        .collect()
}

pub fn all_entries() -> Vec<ProcEntry> {
    pids()
        .into_iter()
        .filter_map(|pid| {
            let info = bsd_info(pid)?;
            Some(ProcEntry {
                pid: info.pbi_pid,
                ppid: info.pbi_ppid,
                pgid: info.pbi_pgid,
                tdev: info.e_tdev,
                tpgid: info.e_tpgid,
                start_time_us: info
                    .pbi_start_tvsec
                    .saturating_mul(1_000_000)
                    .saturating_add(info.pbi_start_tvusec),
                is_zombie: info.pbi_status == SZOMB,
            })
        })
        .collect()
}

pub fn start_time(pid: u32) -> Option<u64> {
    let info = bsd_info(pid)?;
    if info.pbi_status == SZOMB {
        return None;
    }
    Some(
        info.pbi_start_tvsec
            .saturating_mul(1_000_000)
            .saturating_add(info.pbi_start_tvusec),
    )
}

fn sysctl_string(name: &CStr) -> Option<String> {
    let mut size: libc::size_t = 0;
    // SAFETY: standard sysctlbyname size query.
    let rc = unsafe { libc::sysctlbyname(name.as_ptr(), ptr::null_mut(), &mut size, ptr::null_mut(), 0) };
    if rc != 0 || size == 0 {
        return None;
    }
    let mut buf = vec![0u8; size];
    // SAFETY: `buf` is sized to `size`.
    let rc = unsafe { libc::sysctlbyname(name.as_ptr(), buf.as_mut_ptr().cast(), &mut size, ptr::null_mut(), 0) };
    if rc != 0 {
        return None;
    }
    buf.truncate(size);
    while buf.last() == Some(&0) {
        buf.pop();
    }
    String::from_utf8(buf).ok().filter(|s| !s.is_empty())
}

pub fn boot_id() -> Option<String> {
    sysctl_string(c"kern.bootsessionuuid")
}

pub fn hostname() -> Option<String> {
    sysctl_string(c"kern.hostname")
}

fn procargs2_raw(pid: u32) -> Option<Vec<u8>> {
    let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid as i32];
    let mut size: libc::size_t = 0;
    // SAFETY: standard sysctl size query.
    let rc = unsafe { libc::sysctl(mib.as_mut_ptr(), 3, ptr::null_mut(), &mut size, ptr::null_mut(), 0) };
    if rc != 0 || size == 0 {
        return None;
    }
    let mut buf = vec![0u8; size];
    // SAFETY: `buf` is sized to `size`.
    let rc = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            3,
            buf.as_mut_ptr().cast(),
            &mut size,
            ptr::null_mut(),
            0,
        )
    };
    if rc != 0 {
        return None;
    }
    buf.truncate(size);
    Some(buf)
}

pub fn cmdline(pid: u32) -> Option<Vec<String>> {
    let raw = procargs2_raw(pid)?;
    parse_procargs2(&raw).map(|p| p.argv)
}

pub fn environ_var(pid: u32, name: &str) -> Option<String> {
    let raw = procargs2_raw(pid)?;
    parse_procargs2(&raw)?
        .env
        .into_iter()
        .find_map(|(k, v)| (k == name).then_some(v))
}

pub fn exe_path(pid: u32) -> Option<String> {
    let mut buf = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    // SAFETY: `buf` has PROC_PIDPATHINFO_MAXSIZE bytes.
    let len = unsafe { libc::proc_pidpath(pid as i32, buf.as_mut_ptr().cast(), buf.len() as u32) };
    if len <= 0 {
        return None;
    }
    buf.truncate(len as usize);
    String::from_utf8(buf).ok().filter(|s| !s.is_empty())
}

pub fn cwd(pid: u32) -> Option<String> {
    let mut info: libc::proc_vnodepathinfo = unsafe { mem::zeroed() };
    let size = mem::size_of::<libc::proc_vnodepathinfo>() as i32;
    // SAFETY: `info` is properly sized for PROC_PIDVNODEPATHINFO.
    let ret = unsafe {
        libc::proc_pidinfo(
            pid as i32,
            libc::PROC_PIDVNODEPATHINFO,
            0,
            (&mut info as *mut libc::proc_vnodepathinfo).cast(),
            size,
        )
    };
    if ret <= 0 {
        return None;
    }
    // SAFETY: `vip_path` is a NUL-terminated fixed-size char array.
    let path = unsafe { CStr::from_ptr(info.pvi_cdir.vip_path.as_ptr().cast::<libc::c_char>()) };
    let s = path.to_string_lossy().into_owned();
    (!s.is_empty()).then_some(s)
}

pub fn open_files(pid: u32) -> Vec<PathBuf> {
    // SAFETY: querying buffer size with null pointer.
    let needed = unsafe { libc::proc_pidinfo(pid as i32, libc::PROC_PIDLISTFDS, 0, ptr::null_mut(), 0) };
    if needed <= 0 {
        return Vec::new();
    }
    let fd_size = mem::size_of::<libc::proc_fdinfo>();
    let capacity = (needed as usize / fd_size) + 16;
    let mut fds: Vec<libc::proc_fdinfo> = Vec::with_capacity(capacity);
    // SAFETY: `fds` has capacity for `capacity * fd_size` bytes.
    let ret = unsafe {
        libc::proc_pidinfo(
            pid as i32,
            libc::PROC_PIDLISTFDS,
            0,
            fds.as_mut_ptr().cast(),
            (capacity * fd_size) as i32,
        )
    };
    if ret <= 0 {
        return Vec::new();
    }
    let count = ret as usize / fd_size;
    // SAFETY: `proc_pidinfo` wrote `count` entries.
    unsafe { fds.set_len(count) };

    let mut out = Vec::new();
    let vnode_size = mem::size_of::<VnodeFdInfoWithPath>() as i32;
    for fd in fds {
        if fd.proc_fdtype != libc::PROX_FDTYPE_VNODE as u32 {
            continue;
        }
        let mut vinfo: VnodeFdInfoWithPath = unsafe { mem::zeroed() };
        // SAFETY: `vinfo` is properly sized for PROC_PIDFDVNODEPATHINFO.
        let n = unsafe {
            libc::proc_pidfdinfo(
                pid as i32,
                fd.proc_fd,
                PROC_PIDFDVNODEPATHINFO,
                (&mut vinfo as *mut VnodeFdInfoWithPath).cast(),
                vnode_size,
            )
        };
        if n <= 0 {
            continue;
        }
        // SAFETY: `vip_path` is a NUL-terminated fixed-size char array.
        let cstr = unsafe { CStr::from_ptr(vinfo.pvip.vip_path.as_ptr().cast::<libc::c_char>()) };
        let s = cstr.to_string_lossy();
        if !s.is_empty() {
            out.push(PathBuf::from(s.into_owned()));
        }
    }
    out
}

/// The parent process id.
pub fn ppid(pid: u32) -> Option<u32> {
    Some(bsd_info(pid)?.pbi_ppid)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_own_process() {
        let me = std::process::id();
        assert!(cmdline(me).is_some());
        assert!(start_time(me).is_some());
        assert!(boot_id().is_some());
        assert!(cwd(me).is_some());
        assert!(pids().contains(&me));
    }

    #[test]
    fn sees_open_file() {
        let tmp = tempfile::NamedTempFile::new().unwrap();
        let canonical = tmp.path().canonicalize().unwrap();
        let open = open_files(std::process::id());
        assert!(
            open.iter().any(|p| p == &canonical || p == tmp.path()),
            "expected {} in {open:?}",
            canonical.display()
        );
    }
}
