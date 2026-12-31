// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 yasoteien
//! The thin layer over the system calls that std does not have.
#![allow(unsafe_code)]

use std::ffi::{CString, OsStr};
use std::fs::File;
use std::io::{self, Error, ErrorKind};
use std::mem::{size_of, zeroed};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

pub use libc::{pollfd, POLLIN, POLLOUT};

fn check(r: libc::c_int) -> io::Result<libc::c_int> {
    if r < 0 {
        Err(Error::last_os_error())
    } else {
        Ok(r)
    }
}

fn own(fd: libc::c_int) -> io::Result<OwnedFd> {
    let fd = check(fd)?;
    // SAFETY: the call that returned fd has just made it; nobody else has it.
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

pub fn would_block(e: &Error) -> bool {
    matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted)
}

pub fn uid() -> u32 {
    // SAFETY: no arguments, cannot fail.
    unsafe { libc::getuid() }
}

pub fn poll(fds: &mut [pollfd], timeout: Option<Duration>) {
    // Rounded up, so that a timer has run out when poll returns.
    let ms = timeout.map_or(-1, |t| t.as_micros().div_ceil(1000).min(i32::MAX as u128) as libc::c_int);
    // SAFETY: the pointer and the length are of one slice.
    let r = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, ms) };
    if r < 0 {
        // Interrupted: nothing is ready.
        fds.iter_mut().for_each(|f| f.revents = 0);
    }
}

pub fn read(fd: &impl AsRawFd, buf: &mut [u8]) -> io::Result<usize> {
    // SAFETY: the pointer and the length are of one slice.
    let n = unsafe { libc::read(fd.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len()) };
    usize::try_from(n).map_err(|_| Error::last_os_error())
}

pub fn write(fd: &impl AsRawFd, buf: &[u8]) -> io::Result<usize> {
    // SAFETY: the pointer and the length are of one slice.
    let n = unsafe { libc::write(fd.as_raw_fd(), buf.as_ptr().cast(), buf.len()) };
    usize::try_from(n).map_err(|_| Error::last_os_error())
}

// ---- sockets (SOCK_SEQPACKET: a message arrives whole or not at all)

fn address(path: &Path) -> io::Result<libc::sockaddr_un> {
    // SAFETY: all zero is a valid sockaddr_un.
    let mut a: libc::sockaddr_un = unsafe { zeroed() };
    a.sun_family = libc::AF_UNIX as libc::sa_family_t;
    let bytes = path.as_os_str().as_bytes();
    if bytes.len() >= a.sun_path.len() {
        return Err(Error::new(ErrorKind::InvalidInput, crate::text::LONG_PATH));
    }
    for (to, from) in a.sun_path.iter_mut().zip(bytes) {
        *to = *from as libc::c_char;
    }
    Ok(a)
}

fn seqpacket(flags: libc::c_int) -> io::Result<OwnedFd> {
    // SAFETY: plain numbers.
    own(unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_SEQPACKET | libc::SOCK_CLOEXEC | flags, 0) })
}

pub fn listen(path: &Path) -> io::Result<OwnedFd> {
    let a = address(path)?;
    let s = seqpacket(libc::SOCK_NONBLOCK)?;
    // SAFETY: a is a whole sockaddr_un that lives through the call.
    check(unsafe { libc::bind(s.as_raw_fd(), (&raw const a).cast(), size_of::<libc::sockaddr_un>() as u32) })?;
    // SAFETY: plain numbers.
    check(unsafe { libc::listen(s.as_raw_fd(), 16) })?;
    Ok(s)
}

/// A blocking socket to the server at path.
pub fn connect(path: &Path) -> io::Result<OwnedFd> {
    let a = address(path)?;
    let s = seqpacket(0)?;
    // SAFETY: a is a whole sockaddr_un that lives through the call.
    check(unsafe { libc::connect(s.as_raw_fd(), (&raw const a).cast(), size_of::<libc::sockaddr_un>() as u32) })?;
    check_peer(&s)?;
    Ok(s)
}

pub fn accept(listener: &OwnedFd) -> io::Result<OwnedFd> {
    // SAFETY: the address is not wanted: null pointers are allowed.
    let s = own(unsafe {
        libc::accept4(listener.as_raw_fd(), std::ptr::null_mut(), std::ptr::null_mut(), libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK)
    })?;
    check_peer(&s)?;
    Ok(s)
}

/// The other end must be a process of the same user.
fn check_peer(s: &OwnedFd) -> io::Result<()> {
    let mut c = libc::ucred { pid: 0, uid: u32::MAX, gid: 0 };
    let mut len = size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: c has room for len bytes.
    check(unsafe { libc::getsockopt(s.as_raw_fd(), libc::SOL_SOCKET, libc::SO_PEERCRED, (&raw mut c).cast(), &raw mut len) })?;
    if c.uid == uid() {
        Ok(())
    } else {
        Err(Error::new(ErrorKind::PermissionDenied, crate::text::OTHER_USER))
    }
}

pub fn set_nonblocking(fd: &impl AsRawFd, on: bool) -> io::Result<()> {
    // SAFETY: plain numbers.
    let flags = check(unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_GETFL) })?;
    let flags = if on { flags | libc::O_NONBLOCK } else { flags & !libc::O_NONBLOCK };
    // SAFETY: plain numbers.
    check(unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_SETFL, flags) })?;
    Ok(())
}

pub fn receive_timeout(fd: &OwnedFd, t: Duration) -> io::Result<()> {
    let tv = libc::timeval { tv_sec: t.as_secs() as _, tv_usec: t.subsec_micros() as _ };
    // SAFETY: tv lives through the call and the length is its size.
    check(unsafe {
        libc::setsockopt(fd.as_raw_fd(), libc::SOL_SOCKET, libc::SO_RCVTIMEO, (&raw const tv).cast(), size_of::<libc::timeval>() as u32)
    })?;
    Ok(())
}

const CONTROL: usize = 64;
#[repr(align(8))]
struct Control([u8; CONTROL]);

pub fn send(s: &OwnedFd, data: &[u8], pass: Option<RawFd>) -> io::Result<()> {
    let mut iov = libc::iovec { iov_base: data.as_ptr().cast_mut().cast(), iov_len: data.len() };
    let mut control = Control([0; CONTROL]);
    // SAFETY: all zero is a valid msghdr (no address, no control data).
    let mut m: libc::msghdr = unsafe { zeroed() };
    m.msg_iov = &raw mut iov;
    m.msg_iovlen = 1;
    if let Some(fd) = pass {
        m.msg_control = control.0.as_mut_ptr().cast();
        // SAFETY: CMSG_SPACE/LEN only compute; one descriptor needs far less
        // than CONTROL bytes, so the first header and its data lie inside.
        unsafe {
            m.msg_controllen = libc::CMSG_SPACE(size_of::<RawFd>() as u32) as _;
            let c = libc::CMSG_FIRSTHDR(&raw const m);
            (*c).cmsg_level = libc::SOL_SOCKET;
            (*c).cmsg_type = libc::SCM_RIGHTS;
            (*c).cmsg_len = libc::CMSG_LEN(size_of::<RawFd>() as u32) as _;
            libc::CMSG_DATA(c).cast::<RawFd>().write_unaligned(fd);
        }
    }
    // SAFETY: m points to iov, data and control, which all live here.
    let n = unsafe { libc::sendmsg(s.as_raw_fd(), &raw const m, libc::MSG_NOSIGNAL) };
    if n < 0 {
        Err(Error::last_os_error())
    } else {
        Ok(())
    }
}

/// One message. (0, None) is the end of the connection.
pub fn receive(s: &OwnedFd, buf: &mut [u8]) -> io::Result<(usize, Option<OwnedFd>)> {
    let mut iov = libc::iovec { iov_base: buf.as_mut_ptr().cast(), iov_len: buf.len() };
    let mut control = Control([0; CONTROL]);
    // SAFETY: all zero is a valid msghdr.
    let mut m: libc::msghdr = unsafe { zeroed() };
    m.msg_iov = &raw mut iov;
    m.msg_iovlen = 1;
    m.msg_control = control.0.as_mut_ptr().cast();
    m.msg_controllen = CONTROL as _;
    // SAFETY: m points to iov, buf and control, which all live here.
    let n = unsafe { libc::recvmsg(s.as_raw_fd(), &raw mut m, libc::MSG_CMSG_CLOEXEC) };
    let n = usize::try_from(n).map_err(|_| Error::last_os_error())?;
    let mut passed = None;
    // SAFETY: the kernel filled control up to msg_controllen; the CMSG
    // macros stay inside it. The descriptors in it are new and ours: each
    // gets one owner (the ones not wanted are closed by it).
    unsafe {
        let mut c = libc::CMSG_FIRSTHDR(&raw const m);
        while !c.is_null() {
            if (*c).cmsg_level == libc::SOL_SOCKET && (*c).cmsg_type == libc::SCM_RIGHTS {
                let bytes = ((*c).cmsg_len as usize).saturating_sub(libc::CMSG_LEN(0) as usize);
                for i in 0..bytes / size_of::<RawFd>() {
                    let fd = libc::CMSG_DATA(c).cast::<RawFd>().add(i).read_unaligned();
                    passed = Some(OwnedFd::from_raw_fd(fd));
                }
            }
            c = libc::CMSG_NXTHDR(&raw const m, c);
        }
    }
    if m.msg_flags & libc::MSG_TRUNC != 0 {
        return Err(Error::new(ErrorKind::InvalidData, "message too long"));
    }
    Ok((n, passed))
}

// ---- shared memory

/// A memfd of this many bytes that nobody can make smaller, and a second
/// descriptor of it that can only be read.
pub fn memfd(name: &str, bytes: usize) -> io::Result<(OwnedFd, OwnedFd)> {
    let name = CString::new(name)?;
    // SAFETY: name is a C string that lives through the call.
    let fd = own(unsafe { libc::memfd_create(name.as_ptr(), libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING) })?;
    let file = File::from(fd);
    file.set_len(bytes as u64)?;
    // SAFETY: plain numbers.
    check(unsafe { libc::fcntl(file.as_raw_fd(), libc::F_ADD_SEALS, libc::F_SEAL_SHRINK | libc::F_SEAL_GROW | libc::F_SEAL_SEAL) })?;
    let read_only = File::open(format!("/proc/self/fd/{}", file.as_raw_fd()))?;
    Ok((file.into(), read_only.into()))
}

/// Maps a memfd. For reading only, it must have the size and be sealed.
pub fn map(fd: &OwnedFd, bytes: usize, write: bool) -> io::Result<*mut u32> {
    if !write {
        // SAFETY: plain numbers.
        let seals = check(unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_GET_SEALS) })?;
        if seals & libc::F_SEAL_SHRINK == 0 || File::from(fd.try_clone()?).metadata()?.len() < bytes as u64 {
            return Err(Error::new(ErrorKind::InvalidData, "shared memory"));
        }
    }
    let prot = if write { libc::PROT_READ | libc::PROT_WRITE } else { libc::PROT_READ };
    // SAFETY: a new mapping at an address that the kernel chooses.
    let p = unsafe { libc::mmap(std::ptr::null_mut(), bytes, prot, libc::MAP_SHARED, fd.as_raw_fd(), 0) };
    if p == libc::MAP_FAILED {
        return Err(Error::last_os_error());
    }
    Ok(p.cast())
}

/// # Safety
/// p and bytes are those of `map`, and nothing uses the mapping any more.
pub unsafe fn unmap(p: *mut u32, bytes: usize) {
    // SAFETY: as the caller promises.
    unsafe { libc::munmap(p.cast(), bytes) };
}

// ---- signals and processes

/// The signals come as readable data of the descriptor instead.
pub fn signal_fd(signals: &[libc::c_int]) -> io::Result<OwnedFd> {
    // SAFETY: set is a valid place for sigemptyset to fill; the numbers are
    // signal numbers.
    unsafe {
        let mut set: libc::sigset_t = zeroed();
        libc::sigemptyset(&raw mut set);
        for &s in signals {
            libc::sigaddset(&raw mut set, s);
        }
        check(libc::sigprocmask(libc::SIG_BLOCK, &raw const set, std::ptr::null_mut()))?;
        own(libc::signalfd(-1, &raw const set, libc::SFD_CLOEXEC | libc::SFD_NONBLOCK))
    }
}

/// The signals that arrived.
pub fn signals(fd: &OwnedFd) -> Vec<libc::c_int> {
    const SIZE: usize = size_of::<libc::signalfd_siginfo>();
    let mut out = Vec::new();
    let mut buf = [0u8; SIZE];
    while read(fd, &mut buf).is_ok_and(|n| n == SIZE) {
        // ssi_signo is the first field.
        out.push(u32::from_ne_bytes([buf[0], buf[1], buf[2], buf[3]]) as libc::c_int);
    }
    out
}

pub fn ignore_signals(signals: &[libc::c_int]) {
    for &s in signals {
        // SAFETY: SIG_IGN is a valid handler.
        unsafe { libc::signal(s, libc::SIG_IGN) };
    }
}

/// A child that ended, if there is one.
pub fn reap() -> Option<libc::pid_t> {
    // SAFETY: the status is not wanted: a null pointer is allowed.
    let pid = unsafe { libc::waitpid(-1, std::ptr::null_mut(), libc::WNOHANG) };
    (pid > 0).then_some(pid)
}

pub fn hang_up(pid: libc::pid_t) {
    // SAFETY: plain numbers; pid is a child that is not reaped yet.
    unsafe {
        libc::kill(-pid, libc::SIGHUP);
        libc::kill(pid, libc::SIGHUP);
    }
}

/// Goes on as a process of its own, away from the terminal. The caller
/// gets None when the new one runs; that one gets `keep` back, and every
/// other descriptor is closed: it must not return to code that has some.
/// Must be called while there is one thread only.
pub fn daemonize(keep: OwnedFd) -> io::Result<Option<OwnedFd>> {
    // SAFETY: one thread, so the child has the whole state.
    let pid = check(unsafe { libc::fork() })?;
    if pid > 0 {
        // SAFETY: pid is the child; the status is not wanted.
        unsafe { libc::waitpid(pid, std::ptr::null_mut(), 0) };
        return Ok(None);
    }
    // SAFETY: plain calls in the child; descriptors other than 0 to 3 have no
    // owner here that is used again (the caller only goes on with the result).
    unsafe {
        libc::setsid();
        if libc::fork() != 0 {
            libc::_exit(0);
        }
        let null = libc::open(c"/dev/null".as_ptr(), libc::O_RDWR);
        for fd in 0..3 {
            libc::dup2(null, fd);
        }
        if keep.as_raw_fd() != 3 {
            libc::dup3(keep.as_raw_fd(), 3, libc::O_CLOEXEC);
        }
        std::mem::forget(keep);
        libc::syscall(libc::SYS_close_range, 4u32, u32::MAX, 0u32);
        Ok(Some(OwnedFd::from_raw_fd(3)))
    }
}

// ---- terminals

fn winsize(cols: usize, rows: usize) -> libc::winsize {
    libc::winsize { ws_row: rows as u16, ws_col: cols as u16, ws_xpixel: 0, ws_ypixel: 0 }
}

/// Runs a program in a new pseudo terminal: its master side and the process.
pub fn spawn(mut command: Command, cols: usize, rows: usize) -> io::Result<(OwnedFd, libc::pid_t)> {
    let (mut master, mut slave) = (-1, -1);
    let size = winsize(cols, rows);
    // SAFETY: both numbers have a place; name and termios may be null.
    check(unsafe { libc::openpty(&raw mut master, &raw mut slave, std::ptr::null_mut(), std::ptr::null_mut(), &raw const size) })?;
    let (master, slave) = (own(master)?, own(slave)?);
    for fd in [&master, &slave] {
        // SAFETY: plain numbers.
        check(unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC) })?;
    }
    set_nonblocking(&master, true)?;
    command.stdin(slave.try_clone()?).stdout(slave.try_clone()?).stderr(slave);
    // SAFETY: only async-signal-safe calls between fork and exec.
    unsafe {
        command.pre_exec(|| {
            for s in [libc::SIGHUP, libc::SIGINT, libc::SIGQUIT, libc::SIGPIPE, libc::SIGCHLD, libc::SIGTERM, libc::SIGTSTP] {
                libc::signal(s, libc::SIG_DFL);
            }
            let mut none: libc::sigset_t = zeroed();
            libc::sigemptyset(&raw mut none);
            libc::sigprocmask(libc::SIG_SETMASK, &raw const none, std::ptr::null_mut());
            check(libc::setsid())?;
            check(libc::ioctl(0, libc::TIOCSCTTY, 0))?;
            Ok(())
        });
    }
    let child = command.spawn()?;
    Ok((master, child.id() as libc::pid_t))
}

pub fn set_size(master: &OwnedFd, cols: usize, rows: usize) {
    let size = winsize(cols, rows);
    // SAFETY: size lives through the call.
    unsafe { libc::ioctl(master.as_raw_fd(), libc::TIOCSWINSZ, &raw const size) };
}

pub fn size(fd: &impl AsRawFd) -> Option<(usize, usize)> {
    let mut w = winsize(0, 0);
    // SAFETY: w has the room that TIOCGWINSZ fills.
    let r = unsafe { libc::ioctl(fd.as_raw_fd(), libc::TIOCGWINSZ, &raw mut w) };
    (r == 0 && w.ws_col > 0 && w.ws_row > 0).then_some((w.ws_col as usize, w.ws_row as usize))
}

/// The process group that has the terminal now.
pub fn foreground(master: &OwnedFd) -> Option<libc::pid_t> {
    // SAFETY: plain number.
    let pid = unsafe { libc::tcgetpgrp(master.as_raw_fd()) };
    (pid > 0).then_some(pid)
}

/// The terminal of standard input, opened anew: being non-blocking stays
/// with this descriptor and does not reach the shell that shares fd 0.
pub fn open_terminal() -> io::Result<OwnedFd> {
    let mut name = [0u8; 256];
    // SAFETY: name has the room that is told. (ttyname_r gives the number of
    // the error.)
    let r = unsafe { libc::ttyname_r(0, name.as_mut_ptr().cast(), name.len()) };
    if r != 0 {
        return Err(Error::from_raw_os_error(r));
    }
    let end = name.iter().position(|&b| b == 0).unwrap_or(name.len());
    let mut o = File::options();
    use std::os::unix::fs::OpenOptionsExt;
    o.read(true).write(true).custom_flags(libc::O_NOCTTY | libc::O_NONBLOCK);
    match o.open(OsStr::from_bytes(&name[..end])) {
        // It may belong to somebody else by now: after an X server, logind
        // gives the console back to root, and su changes the user. The other
        // name of the same terminal is open to all who sit at it.
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
            let f = o.open("/dev/tty").map_err(|_| e)?;
            let mut number: libc::c_uint = 0;
            // SAFETY: number is what TIOCGDEV fills.
            let known = unsafe { libc::ioctl(f.as_raw_fd(), libc::TIOCGDEV as _, &raw mut number) } == 0;
            if known && Some(libc::dev_t::from(number)) == device(0) {
                Ok(f.into())
            } else {
                Err(io::ErrorKind::PermissionDenied.into())
            }
        }
        r => Ok(r?.into()),
    }
}

/// The number of a device that is open.
fn device(fd: RawFd) -> Option<libc::dev_t> {
    // SAFETY: stat is a whole struct.
    unsafe {
        let mut stat: libc::stat = zeroed();
        (libc::fstat(fd, &raw mut stat) == 0).then_some(stat.st_rdev as libc::dev_t)
    }
}

/// The state of the terminal of standard input, to be put back later.
pub struct State(libc::termios);

impl State {
    pub fn now() -> Option<State> {
        // SAFETY: all zero is a valid termios; tcgetattr fills it.
        unsafe {
            let mut t: libc::termios = zeroed();
            (libc::tcgetattr(0, &raw mut t) == 0).then_some(State(t))
        }
    }
    pub fn put_back(&self) {
        // SAFETY: self.0 is a whole termios.
        unsafe { libc::tcsetattr(0, libc::TCSANOW, &raw const self.0) };
    }
}

/// Raw mode; the old state comes back when it goes.
pub struct Raw {
    fd: OwnedFd,
    old: libc::termios,
}

impl Raw {
    pub fn new(fd: &OwnedFd) -> io::Result<Raw> {
        let fd = fd.try_clone()?;
        // SAFETY: all zero is a valid termios; tcgetattr fills it.
        let old = unsafe {
            let mut t: libc::termios = zeroed();
            check(libc::tcgetattr(fd.as_raw_fd(), &raw mut t))?;
            t
        };
        let mut raw = old;
        // SAFETY: raw is a whole termios.
        unsafe {
            libc::cfmakeraw(&raw mut raw);
            check(libc::tcsetattr(fd.as_raw_fd(), libc::TCSADRAIN, &raw const raw))?;
        }
        Ok(Raw { fd, old })
    }
}

impl Drop for Raw {
    fn drop(&mut self) {
        // What was typed ahead stays for the shell (no TCSAFLUSH).
        // SAFETY: old is a whole termios.
        unsafe { libc::tcsetattr(self.fd.as_raw_fd(), libc::TCSANOW, &raw const self.old) };
    }
}

/// Hours, minutes and the seconds until the next minute.
pub fn clock() -> (u32, u32, u32) {
    // SAFETY: localtime_r fills t, which all zero is valid for.
    let t = unsafe {
        let now = libc::time(std::ptr::null_mut());
        let mut t: libc::tm = zeroed();
        libc::localtime_r(&raw const now, &raw mut t);
        t
    };
    (t.tm_hour as u32, t.tm_min as u32, 60 - (t.tm_sec as u32).min(59))
}

// ---- threads and children

/// Puts this thread on the CPUs from 1 on: the interrupts of USB and Wi-Fi
/// all go to CPU 0. realtime: before the ordinary ones, if that is allowed.
pub fn place_thread(realtime: bool) {
    // SAFETY: set is a whole cpu_set_t, for which all zero is valid; the
    // other calls take plain numbers and param. 0 is this thread.
    unsafe {
        let count = libc::sysconf(libc::_SC_NPROCESSORS_ONLN).clamp(1, 64) as usize;
        if count > 1 {
            let mut set: libc::cpu_set_t = zeroed();
            for c in 1..count {
                libc::CPU_SET(c, &mut set);
            }
            libc::sched_setaffinity(0, size_of::<libc::cpu_set_t>(), &raw const set);
        }
        if realtime {
            let param = libc::sched_param { sched_priority: 20 };
            libc::sched_setscheduler(0, libc::SCHED_FIFO, &raw const param);
        }
    }
}

/// The child gets SIGTERM when this process is gone, and may use all CPUs
/// again. Must be started from the main thread, whose end is what counts.
pub fn die_with_parent(command: &mut Command) {
    let parent = std::process::id() as libc::pid_t;
    // SAFETY: only async-signal-safe calls between fork and exec.
    unsafe {
        command.pre_exec(move || {
            check(libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM as libc::c_ulong))?;
            if libc::getppid() != parent {
                return Err(Error::from(ErrorKind::BrokenPipe));
            }
            let mut none: libc::sigset_t = zeroed();
            libc::sigemptyset(&raw mut none);
            libc::sigprocmask(libc::SIG_SETMASK, &raw const none, std::ptr::null_mut());
            let mut all: libc::cpu_set_t = zeroed();
            for c in 0..64 {
                libc::CPU_SET(c, &mut all);
            }
            libc::sched_setaffinity(0, size_of::<libc::cpu_set_t>(), &raw const all);
            Ok(())
        });
    }
}

/// Two ends of a connection, for messages as in `send` and `receive`.
pub fn pair() -> io::Result<(OwnedFd, OwnedFd)> {
    let mut fds = [-1; 2];
    // SAFETY: fds has the room for two descriptors.
    check(unsafe { libc::socketpair(libc::AF_UNIX, libc::SOCK_SEQPACKET | libc::SOCK_CLOEXEC, 0, fds.as_mut_ptr()) })?;
    Ok((own(fds[0])?, own(fds[1])?))
}

/// Makes /dev/null of descriptor 0 and returns what it was: programs started
/// from here on do not get it.
pub fn take_stdin() -> io::Result<OwnedFd> {
    // SAFETY: plain numbers, and a C string.
    unsafe {
        let fd = own(libc::fcntl(0, libc::F_DUPFD_CLOEXEC, 3))?;
        let null = own(libc::open(c"/dev/null".as_ptr(), libc::O_RDWR | libc::O_CLOEXEC))?;
        check(libc::dup2(null.as_raw_fd(), 0))?;
        Ok(fd)
    }
}

/// Something to wake a poll with.
pub fn event_fd() -> io::Result<OwnedFd> {
    // SAFETY: plain numbers.
    own(unsafe { libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK) })
}
pub fn raise(event: &OwnedFd) {
    let _ = write(event, &1u64.to_ne_bytes());
}
pub fn lower(event: &OwnedFd) {
    let _ = read(event, &mut [0; 8]);
}

/// Readable when something appears in a directory or gets other rights.
pub fn watch(dir: &Path) -> io::Result<OwnedFd> {
    let path = CString::new(dir.as_os_str().as_bytes())?;
    // SAFETY: plain numbers; path is a C string that lives through the call.
    unsafe {
        let fd = own(libc::inotify_init1(libc::IN_CLOEXEC | libc::IN_NONBLOCK))?;
        check(libc::inotify_add_watch(fd.as_raw_fd(), path.as_ptr(), libc::IN_CREATE | libc::IN_ATTRIB))?;
        Ok(fd)
    }
}

// ---- keyboards (evdev)

/// Numbers up to KEY_MAX as bits.
pub const KEY_BYTES: usize = 96;
pub type KeyBits = [u8; KEY_BYTES];

pub fn has_bit(bits: &KeyBits, code: u16) -> bool {
    bits.get(code as usize / 8).is_some_and(|b| b >> (code % 8) & 1 != 0)
}
pub fn set_bit(bits: &mut KeyBits, code: u16, on: bool) {
    if let Some(b) = bits.get_mut(code as usize / 8) {
        *b = if on { *b | 1 << (code % 8) } else { *b & !(1 << (code % 8)) };
    }
}

const fn evdev_read(number: u32, size: usize) -> u32 {
    2 << 30 | (size as u32) << 16 | (b'E' as u32) << 8 | number
}

/// The keys that a device has, or None: it is something else.
pub fn device_keys(fd: &OwnedFd) -> Option<KeyBits> {
    let mut bits = [0; KEY_BYTES];
    // SAFETY: EVIOCGBIT(EV_KEY) fills at most the size in its number.
    let r = unsafe { libc::ioctl(fd.as_raw_fd(), evdev_read(0x21, KEY_BYTES) as _, bits.as_mut_ptr()) };
    (r > 0).then_some(bits)
}
/// The keys that are down now.
pub fn device_down(fd: &OwnedFd) -> KeyBits {
    let mut bits = [0; KEY_BYTES];
    // SAFETY: EVIOCGKEY fills at most the size in its number.
    unsafe { libc::ioctl(fd.as_raw_fd(), evdev_read(0x18, KEY_BYTES) as _, bits.as_mut_ptr()) };
    bits
}
pub fn device_name(fd: &OwnedFd) -> String {
    let mut name = [0u8; 256];
    // SAFETY: EVIOCGNAME fills at most the size in its number.
    let n = unsafe { libc::ioctl(fd.as_raw_fd(), evdev_read(0x06, name.len()) as _, name.as_mut_ptr()) };
    let name = &name[..usize::try_from(n).unwrap_or(0).min(256)];
    String::from_utf8_lossy(name).trim_end_matches('\0').into()
}
/// Nobody else gets its events from now on, until fd is closed.
pub fn grab(fd: &OwnedFd) -> bool {
    // SAFETY: EVIOCGRAB takes a plain number.
    unsafe { libc::ioctl(fd.as_raw_fd(), 0x4004_4590 as _, 1) == 0 }
}

/// Kind, code, value and time (CLOCK_REALTIME, microseconds).
pub struct DeviceEvent(pub u16, pub u16, pub i32, pub u64);

/// What a device tells. The time in it has two longs, whatever libc makes
/// of its own time types.
pub fn device_events(fd: &OwnedFd, out: &mut Vec<DeviceEvent>) -> io::Result<()> {
    const LONG: usize = size_of::<libc::c_ulong>();
    const SIZE: usize = 2 * LONG + 8;
    let mut buf = [0u8; 64 * SIZE];
    let n = read(fd, &mut buf)?;
    #[allow(clippy::unnecessary_cast)] // it has 32 bits on the Pomera
    let long = |b: &[u8]| b.try_into().map_or(0, libc::c_ulong::from_ne_bytes) as u64;
    for e in buf[..n].as_chunks::<SIZE>().0 {
        let time = long(&e[..LONG]) * 1_000_000 + long(&e[LONG..2 * LONG]);
        let e = &e[2 * LONG..];
        out.push(DeviceEvent(u16::from_ne_bytes([e[0], e[1]]), u16::from_ne_bytes([e[2], e[3]]), i32::from_ne_bytes([e[4], e[5], e[6], e[7]]), time));
    }
    Ok(())
}

// ---- the console

const VT_SETMODE: u32 = 0x5602;
const VT_GETSTATE: u32 = 0x5603;
const VT_RELDISP: u32 = 0x5605;
const VT_ACTIVATE: u32 = 0x5606;
const KDGKBENT: u32 = 0x4b46;
const KDGKBLED: u32 = 0x4b64;

/// Which console this is, and which one is shown. None: it is none.
pub fn console(fd: &OwnedFd) -> Option<(u32, u32)> {
    #[repr(C)]
    struct State {
        active: u16,
        signal: u16,
        state: u16,
    }
    let mut s = State { active: 0, signal: 0, state: 0 };
    // SAFETY: s is what VT_GETSTATE fills.
    let ok = unsafe { libc::ioctl(fd.as_raw_fd(), VT_GETSTATE as _, &raw mut s) == 0 };
    // /dev/tty stands for the terminal of standard input here.
    let own = device(fd.as_raw_fd()).filter(|d| libc::major(*d) != 5).or_else(|| device(0))?;
    (ok && libc::major(own) == 4).then(|| (libc::minor(own) as u32, s.active as u32))
}

/// signals: this process is asked, with these two, before another console is
/// shown and when this one is again. None: it is not asked any more. When
/// the process is gone, the kernel goes back to that by itself.
pub fn console_switching(fd: &OwnedFd, signals: Option<(libc::c_int, libc::c_int)>) -> io::Result<()> {
    #[repr(C)]
    struct Mode {
        mode: u8,
        wait: u8,
        release: i16,
        acquire: i16,
        unused: i16,
    }
    let (release, acquire) = signals.unwrap_or((0, 0));
    let m = Mode { mode: signals.is_some() as u8, wait: 0, release: release as i16, acquire: acquire as i16, unused: 0 };
    // SAFETY: m is a whole struct vt_mode.
    check(unsafe { libc::ioctl(fd.as_raw_fd(), VT_SETMODE as _, &raw const m) }).map(|_| ())
}
/// The answer to the first signal (go on) and to the second (it is seen).
pub fn console_answer(fd: &OwnedFd, acquired: bool) {
    // SAFETY: plain numbers.
    unsafe { libc::ioctl(fd.as_raw_fd(), VT_RELDISP as _, if acquired { 2 } else { 1 }) };
}
pub fn console_show(fd: &OwnedFd, number: u32) {
    // SAFETY: plain numbers.
    unsafe { libc::ioctl(fd.as_raw_fd(), VT_ACTIVATE as _, number as libc::c_ulong) };
}

/// What a key does by the console's own table (loadkeys): 0xf000 ^ a code
/// point, or a kind and a value. table: 1 Shift, 2 AltGr.
pub fn console_key(fd: &OwnedFd, table: u8, code: u8) -> Option<u16> {
    #[repr(C)]
    struct Entry {
        table: u8,
        index: u8,
        value: u16,
    }
    let mut e = Entry { table, index: code, value: 0 };
    // SAFETY: e is a whole struct kbentry.
    (unsafe { libc::ioctl(fd.as_raw_fd(), KDGKBENT as _, &raw mut e) } == 0).then_some(e.value)
}
/// Num Lock and Caps Lock.
pub fn console_locks(fd: &OwnedFd) -> (bool, bool) {
    let mut flags = 0u8;
    // SAFETY: KDGKBLED fills one byte.
    unsafe { libc::ioctl(fd.as_raw_fd(), KDGKBLED as _, &raw mut flags) };
    (flags & 2 != 0, flags & 4 != 0)
}

/// How far CLOCK_REALTIME is ahead of CLOCK_MONOTONIC, in microseconds.
pub fn clock_distance() -> i64 {
    let now = |clock| {
        // SAFETY: t has the room that clock_gettime fills.
        unsafe {
            let mut t: libc::timespec = zeroed();
            libc::clock_gettime(clock, &raw mut t);
            t.tv_sec as i64 * 1_000_000 + t.tv_nsec as i64 / 1000
        }
    };
    now(libc::CLOCK_REALTIME) - now(libc::CLOCK_MONOTONIC)
}

// ---- for the tests

/// The next read of the file comes from the disk.
#[cfg(test)]
pub fn forget_file(fd: &OwnedFd) {
    // SAFETY: plain numbers.
    unsafe {
        libc::fdatasync(fd.as_raw_fd());
        libc::posix_fadvise(fd.as_raw_fd(), 0, 0, libc::POSIX_FADV_DONTNEED);
    }
}
/// What this process has used of the processor.
#[cfg(test)]
pub fn cpu_time() -> Duration {
    // SAFETY: t has the room that clock_gettime fills.
    unsafe {
        let mut t: libc::timespec = zeroed();
        libc::clock_gettime(libc::CLOCK_PROCESS_CPUTIME_ID, &raw mut t);
        Duration::new(t.tv_sec as u64, t.tv_nsec as u32)
    }
}
