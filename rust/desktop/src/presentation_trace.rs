use std::{
    cell::RefCell,
    fs::OpenOptions,
    io::{BufWriter, Write},
    path::PathBuf,
};

use windows::{
    Win32::{
        Foundation::HWND,
        Graphics::Dxgi::{
            DXGI_FRAME_STATISTICS, DXGI_FRAME_STATISTICS_MEDIA, IDXGISwapChain1,
            IDXGISwapChainMedia,
        },
    },
    core::Interface,
};

#[link(name = "kernel32")]
unsafe extern "system" {
    fn QueryPerformanceCounter(counter: *mut i64) -> i32;
    fn QueryPerformanceFrequency(frequency: *mut i64) -> i32;
}

struct Sample {
    window: usize,
    qpc: i64,
    submitted: u32,
    statistics: DXGI_FRAME_STATISTICS,
    result: i32,
    accepted: bool,
    copy_ticks: i64,
    present_ticks: i64,
}

pub fn timestamp() -> i64 {
    let mut counter = 0;
    unsafe { QueryPerformanceCounter(&mut counter) };
    counter
}

pub struct PresentationTrace {
    output: PathBuf,
    statistics: bool,
    samples: RefCell<Vec<Sample>>,
}

impl PresentationTrace {
    pub fn from_environment() -> Option<Self> {
        let output = PathBuf::from(std::env::var_os("PRISMGLASS_PRESENTATION_TRACE")?);
        output.is_absolute().then_some(Self {
            output,
            statistics: std::env::var_os("PRISMGLASS_DXGI_STATISTICS").is_some(),
            samples: RefCell::new(Vec::with_capacity(4096)),
        })
    }

    pub fn record(
        &self,
        window: HWND,
        chain: &IDXGISwapChain1,
        copy_started: i64,
        present_started: i64,
        accepted: bool,
    ) {
        let mut samples = self.samples.borrow_mut();
        if samples.len() >= 16_384 {
            return;
        }
        let qpc = timestamp();
        let mut statistics = DXGI_FRAME_STATISTICS::default();
        unsafe {
            if !accepted || !self.statistics {
                samples.push(Sample {
                    window: window.0 as usize,
                    qpc,
                    submitted: 0,
                    statistics,
                    result: if accepted { -1 } else { -2 },
                    accepted,
                    copy_ticks: present_started - copy_started,
                    present_ticks: qpc - present_started,
                });
                return;
            }
            let result = chain
                .GetFrameStatistics(&mut statistics)
                .err()
                .map_or(0, |error| error.code().0);
            if statistics.SyncQPCTime == 0
                && let Ok(media) = chain.cast::<IDXGISwapChainMedia>()
            {
                let mut alternate = DXGI_FRAME_STATISTICS_MEDIA::default();
                if media.GetFrameStatisticsMedia(&mut alternate).is_ok()
                    && alternate.SyncQPCTime != 0
                {
                    statistics.PresentCount = alternate.PresentCount;
                    statistics.PresentRefreshCount = alternate.PresentRefreshCount;
                    statistics.SyncRefreshCount = alternate.SyncRefreshCount;
                    statistics.SyncQPCTime = alternate.SyncQPCTime;
                }
            }
            samples.push(Sample {
                window: window.0 as usize,
                qpc,
                submitted: chain.GetLastPresentCount().unwrap_or_default(),
                result: if statistics.SyncQPCTime != 0 {
                    0
                } else {
                    result
                },
                statistics,
                accepted,
                copy_ticks: present_started - copy_started,
                present_ticks: qpc - present_started,
            });
        }
    }
}

impl Drop for PresentationTrace {
    fn drop(&mut self) {
        let write = || -> std::io::Result<()> {
            let mut frequency = 0;
            unsafe { QueryPerformanceFrequency(&mut frequency) };
            let mut output = BufWriter::new(
                OpenOptions::new()
                    .create_new(true)
                    .write(true)
                    .open(&self.output)?,
            );
            writeln!(
                output,
                "hwnd,qpc,frequency,submitted,presented,presentRefresh,syncRefresh,syncQpc,hresult,accepted,copyTicks,presentApiTicks"
            )?;
            for sample in self.samples.borrow().iter() {
                let stats = sample.statistics;
                writeln!(
                    output,
                    "{},{qpc},{frequency},{},{},{},{},{},{},{},{},{}",
                    sample.window,
                    sample.submitted,
                    stats.PresentCount,
                    stats.PresentRefreshCount,
                    stats.SyncRefreshCount,
                    stats.SyncQPCTime,
                    sample.result,
                    sample.accepted,
                    sample.copy_ticks,
                    sample.present_ticks,
                    qpc = sample.qpc
                )?;
            }
            output.flush()
        };
        if let Err(error) = write() {
            eprintln!("Presentation trace · {error}");
        }
    }
}
