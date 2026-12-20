use std::{
    fs::File,
    io::{self, Read, Write},
    os::fd::{AsRawFd, RawFd},
    process::Child,
    time::{Duration, Instant},
};

use liris::plugin_bounce::validate_offline_pcm;
use serde_json::json;

use super::super::stream::Monitor;
use crate::Result;

mod monitoring;
use monitoring::MonitorMix;

pub(super) const BLOCK: usize = 1024;
const READY: u8 = 1;
const STRIDE: usize = 8;
pub(super) const IDLE: Duration = Duration::from_secs(2);
const RESPONSE: Duration = Duration::from_millis(250);
const SESSION: Duration = Duration::from_secs(30);

pub(super) fn exchange(
    child: &mut Child,
    pipe: File,
    rate: u32,
    total: u32,
    started: Instant,
    label: &str,
    monitor: Option<Monitor>,
) -> Result<Instant> {
    let replies = child
        .stdout
        .take()
        .ok_or_else(|| format!("{label} stream has no reply channel"))?;
    let input = PollIo::new(io::stdin().as_raw_fd())?;
    let output = PollIo::new(io::stdout().as_raw_fd())?;
    let worker_in = PollIo::new(pipe.as_raw_fd())?;
    let worker_out = PollIo::new(replies.as_raw_fd())?;
    let end = started + SESSION;
    let mut status = [0];
    worker_out.read_exact(
        &mut status,
        started + IDLE,
        &format!("{label} stream startup"),
    )?;
    if status != [READY] {
        return Err(format!("Invalid {label} worker startup reply"));
    }
    let mut ready = json!({"status":"ready","version":1,"sample_rate":rate,"frames":total,"block_frames":BLOCK});
    if let Some(settings) = monitor {
        ready["monitor"] =
            json!({"wet":settings.wet,"gain_db":settings.gain_db,"meter_per_block":true});
    }
    report(ready, deadline(end, IDLE))?;
    let mut monitor = monitor.map(MonitorMix::new);
    let mut buffer = [0; BLOCK * STRIDE];
    let request = format!("{label} worker request");
    let reply = format!("{label} worker reply");
    for start in (0..total).step_by(BLOCK) {
        let length = (total - start).min(BLOCK as u32) as usize * STRIDE;
        let block = &mut buffer[..length];
        input.read_exact(block, deadline(end, IDLE), "PCM input")?;
        validate_offline_pcm(block)?;
        if let Some(monitor) = &mut monitor {
            monitor.save_input(block);
        }
        let expires = deadline(end, RESPONSE);
        worker_in.write_all(block, expires, &request)?;
        worker_out.read_exact(block, expires, &reply)?;
        validate_offline_pcm(block)?;
        let meter = monitor
            .as_ref()
            .map(|monitor| monitor.process(start, block));
        output.write_all(block, deadline(end, IDLE), "PCM output")?;
        if let Some(meter) = meter {
            report(meter, deadline(end, IDLE))?;
        }
    }
    if input.read(&mut status, deadline(end, IDLE), "PCM end of input")? != 0 {
        return Err("Stream input exceeds the declared frame count".into());
    }
    let expires = deadline(end, RESPONSE);
    if worker_out.read(&mut status, expires, &format!("{label} stream cleanup"))? != 0 {
        return Err(format!(
            "{label} worker returned more than the declared sample count"
        ));
    }
    Ok(expires)
}

pub(super) fn complete(rate: u32, frames: u32, started: Instant) -> Result<()> {
    report(
        json!({"status":"complete","version":1,"sample_rate":rate,"frames":frames}),
        deadline(started + SESSION, IDLE),
    )
}

fn report(status: serde_json::Value, expires: Instant) -> Result<()> {
    let output = PollIo::new(io::stderr().as_raw_fd())?;
    output.write_all(
        format!("{status}\n").as_bytes(),
        expires,
        "stream status output",
    )
}

fn deadline(end: Instant, budget: Duration) -> Instant {
    end.min(Instant::now() + budget)
}

pub(super) fn worker_blocks(
    label: &str,
    total: u32,
    mut process: impl FnMut(u32, &mut [u8]) -> Result<()>,
) -> Result<()> {
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    write_worker(&mut output, &[READY])?;
    let mut samples = [0; BLOCK * STRIDE];
    for start in (0..total).step_by(BLOCK) {
        let length = (total - start).min(BLOCK as u32) as usize * STRIDE;
        let block = &mut samples[..length];
        input
            .read_exact(block)
            .map_err(|error| format!("Incomplete {label} block: {error}"))?;
        validate_offline_pcm(block)?;
        process(start, block)?;
        validate_offline_pcm(block)?;
        write_worker(&mut output, block)?;
    }
    Ok(())
}

fn write_worker(output: &mut impl Write, bytes: &[u8]) -> Result<()> {
    output
        .write_all(bytes)
        .and_then(|()| output.flush())
        .map_err(|error| error.to_string())
}

struct PollIo {
    fd: RawFd,
    old_flags: libc::c_int,
}

impl PollIo {
    fn new(fd: RawFd) -> Result<Self> {
        let old_flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
        if old_flags < 0
            || unsafe { libc::fcntl(fd, libc::F_SETFL, old_flags | libc::O_NONBLOCK) } < 0
        {
            return Err(format!(
                "Cannot set up bounded stream I/O: {}",
                io::Error::last_os_error()
            ));
        }
        Ok(Self { fd, old_flags })
    }

    fn read(&self, data: &mut [u8], expires: Instant, label: &str) -> Result<usize> {
        self.transfer(libc::POLLIN, expires, label, || unsafe {
            libc::read(self.fd, data.as_mut_ptr().cast(), data.len())
        })
    }

    fn read_exact(&self, mut data: &mut [u8], expires: Instant, label: &str) -> Result<()> {
        while !data.is_empty() {
            let count = self.read(data, expires, label)?;
            if count == 0 {
                return Err(format!("{label} closed before all expected bytes arrived"));
            }
            data = &mut data[count..];
        }
        Ok(())
    }

    fn write_all(&self, mut data: &[u8], expires: Instant, label: &str) -> Result<()> {
        while !data.is_empty() {
            let count = self.transfer(libc::POLLOUT, expires, label, || unsafe {
                libc::write(self.fd, data.as_ptr().cast(), data.len())
            })?;
            if count == 0 {
                return Err(format!("{label} accepted no bytes"));
            }
            data = &data[count..];
        }
        Ok(())
    }

    fn transfer(
        &self,
        events: libc::c_short,
        expires: Instant,
        label: &str,
        mut operation: impl FnMut() -> isize,
    ) -> Result<usize> {
        loop {
            let remaining = expires.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(format!("{label} timed out"));
            }
            let mut fd = libc::pollfd {
                fd: self.fd,
                events,
                revents: 0,
            };
            let result = unsafe { libc::poll(&mut fd, 1, remaining.as_millis().max(1) as i32) };
            if result > 0 {
                let count = operation();
                if count >= 0 {
                    return Ok(count as usize);
                }
            } else if result == 0 {
                continue;
            }
            let error = io::Error::last_os_error();
            if !matches!(
                error.kind(),
                io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock
            ) {
                return Err(format!("{label}: {error}"));
            }
        }
    }
}

impl Drop for PollIo {
    fn drop(&mut self) {
        // The caller may share a redirected descriptor's open file description.
        unsafe { libc::fcntl(self.fd, libc::F_SETFL, self.old_flags) };
    }
}
