//! ASIO is duplex. One driver owns the clock, capture and monitor outputs.
//! Keep its COM apartment and all driver objects on a single control thread.
#[cfg(windows)]
use super::*;
#[cfg(windows)]
use maolan_asio::{self as asio, stream::event, Driver};

#[derive(Clone, Copy, Debug)]
struct Route {
    input: usize,
    first: usize,
    mono: bool,
}

impl Route {
    fn new(
        input: usize,
        pair: usize,
        mono: bool,
        ins: usize,
        outs: usize,
        live: bool,
    ) -> Result<Self, &'static str> {
        if live && input >= ins {
            return Err("ASIO: выбранный вход недоступен");
        }
        let first = pair.saturating_mul(2);
        if first >= outs {
            return Err("ASIO: выбранный выход недоступен");
        }
        Ok(Self {
            input,
            first,
            mono: mono || first + 1 == outs,
        })
    }

    fn write(self, ch: usize, dst: &mut [f32], left: &[f32], right: &[f32]) {
        if ch != self.first && ch != self.first + 1 {
            dst.fill(0.);
            return;
        }
        for ((out, &a), &b) in dst.iter_mut().zip(left).zip(right) {
            let sample = if self.mono {
                (a + b) * 0.5
            } else if ch == self.first {
                a
            } else {
                b
            };
            *out = sample.clamp(-1., 1.);
        }
    }
}

#[cfg(windows)]
pub(super) fn drivers() -> Vec<String> {
    // Registry only: opening every installed driver here would steal the interface from the DAW.
    asio::drivers()
        .unwrap_or_default()
        .into_iter()
        .map(|d| d.name)
        .collect()
}

#[cfg(windows)]
pub(super) struct Session {
    stop: Sender<()>,
    thread: Option<JoinHandle<()>>,
}

#[cfg(windows)]
impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.stop.try_send(());
        if let Some(worker) = self.thread.take() {
            let _ = worker.join();
        }
    }
}

#[cfg(windows)]
type Ready = Result<(StreamInfo, Queues), String>;

#[cfg(windows)]
pub(super) fn open(
    e: &Arc<Engine>,
    cfg: &AudioConfig,
    name: &str,
    gtx: Sender<Garbage>,
) -> Result<(ActiveStreams, StreamInfo), String> {
    let (ready, wait) = bounded(1);
    let (stop, quit) = bounded(1);
    let engine = e.clone();
    let config = cfg.clone();
    let device = name.to_owned();
    let thread = std::thread::Builder::new()
        .name("gc-asio".into())
        .spawn(move || {
            if let Err(why) = run(&engine, &config, &device, gtx, &ready, quit) {
                let _ = ready.try_send(Err(format!("ASIO · {device} · {why}")));
            }
        })
        .map_err(|e| e.to_string())?;
    let session = Session {
        stop,
        thread: Some(thread),
    };
    let (info, queues) = wait.recv().map_err(|_| "ASIO: driver thread stopped")??;
    let analysis_worker = queues.start(e, cfg.mode == "live", info.sample_rate);
    Ok((
        ActiveStreams {
            streams: vec![],
            asio: Some(session),
            analysis_worker,
        },
        info,
    ))
}

#[cfg(windows)]
fn run(
    e: &Engine,
    cfg: &AudioConfig,
    name: &str,
    gtx: Sender<Garbage>,
    ready: &Sender<Ready>,
    quit: Receiver<()>,
) -> Result<(), Box<dyn std::error::Error>> {
    let guard = asio::com::initialize().map_err(|hr| format!("COM {hr:?}"))?;
    let descriptor = asio::drivers()?
        .into_iter()
        .find(|d| d.name == name)
        .ok_or("driver unavailable")?;
    let mut driver = Driver::open(&descriptor, &guard)?;
    // Respect UAD Console's clock and buffer. Never change the hardware rate on launch.
    let rate = driver.sample_rate()?;
    let sizes = driver.buffer_sizes()?;
    let (ins, outs) = driver.channels()?;
    if !(8000.0..=384000.0).contains(&rate)
        || !(0..=512).contains(&ins)
        || !(1..=512).contains(&outs)
        || !(1..=65536).contains(&sizes.preferred)
        || sizes.min < 1
        || sizes.min > sizes.preferred
        || sizes.max < sizes.preferred
    {
        return Err("invalid device configuration".into());
    }
    let sr = rate.round() as u32;
    let live = cfg.mode == "live";
    let route = Route::new(
        cfg.channel as usize,
        cfg.output_pair as usize,
        cfg.mono,
        ins as usize,
        outs as usize,
        live,
    )?;
    let names = |count, input| {
        (0..count)
            .map(|i| {
                driver
                    .channel_info(i, input)
                    .map(|c| c.name.trim().to_owned())
                    .unwrap_or_default()
            })
            .collect::<Vec<_>>()
    };
    let input_names = names(ins, true);
    let output_names = names(outs, false);
    let config = asio::StreamConfig {
        sample_rate: rate,
        buffer_size: sizes.preferred as usize,
        num_inputs: if live { route.input + 1 } else { 0 },
        num_outputs: (route.first + 2).min(outs as usize),
    };
    let (tuner, consumer) = rtrb::RingBuffer::new(1 << 16);
    let (mut render, queues) = renderer(e.shared.clone(), sr, live, gtx, Some(tuner), consumer);
    let (started, startup) = bounded(1);
    let mut started = Some(started);
    let mut stream = driver.stream(&config, move |ctx| {
        let frames = ctx.frames();
        // Capture and output closures run sequentially within each bounded chunk.
        let bus = std::cell::RefCell::new(ctx);
        render(
            frames,
            &mut |offset, input| {
                let end = offset + input.len();
                input.copy_from_slice(&bus.borrow().input(route.input)[offset..end]);
            },
            &mut |offset, left, right| {
                let mut bus = bus.borrow_mut();
                for ch in 0..bus.num_outputs() {
                    route.write(
                        ch,
                        &mut bus.output(ch)[offset..offset + left.len()],
                        left,
                        right,
                    );
                }
            },
        );
        if frames > 0 {
            if let Some(tx) = started.take() {
                let _ = tx.try_send(Ok(()));
            }
        }
    })?;
    let latency = stream.latencies().ok();
    stream.start()?;
    await_output(startup, Duration::from_secs(2))?;
    let buffer = stream.buffer_size as u32;
    let (capture, playback) = latency.unwrap_or((buffer as i32, buffer as i32));
    let micros = |n: i32| (n.max(0) as f64 * 1_000_000.0 / rate).round() as u32;
    e.shared
        .in_latency_us
        .store(if live { micros(capture) } else { 0 }, Relaxed);
    e.shared.out_latency_us.store(micros(playback), Relaxed);
    let info = StreamInfo {
        sample_rate: sr,
        buffer,
        output: name.into(),
        input: live.then(|| name.into()),
        in_channels: ins as u16,
        channel: cfg.channel,
        out_channels: outs as u16,
        output_pair: cfg.output_pair,
        output_default_buffer: true,
        sample_rates: vec![sr],
        input_names,
        output_names,
    };
    if ready.send(Ok((info, queues))).is_err() {
        return Ok(());
    }
    while let Err(crossbeam_channel::RecvTimeoutError::Timeout) =
        quit.recv_timeout(Duration::from_millis(100))
    {
        let events = stream.take_events();
        if events & event::OVERLOAD != 0 {
            e.shared.underruns.fetch_add(1, Relaxed);
        }
        if events
            & (event::RESET_REQUESTED | event::BUFFER_SIZE_CHANGED | event::SAMPLE_RATE_CHANGED)
            != 0
        {
            e.shared.live.store(false, Relaxed);
            *e.shared.output_error.lock() =
                Some("ASIO: настройки драйвера изменились. Подключитесь заново.".into());
            break;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn asio_routes_only_the_selected_pair_and_rejects_missing_channels() {
        let route = Route::new(7, 2, false, 16, 8, true).unwrap();
        assert_eq!(route.input, 7);
        let mut output = [[0.8; 2]; 8];
        for (i, dst) in output.iter_mut().enumerate() {
            route.write(i, dst, &[0.25, -2.0], &[1.2, -0.5]);
        }
        assert_eq!(output[4], [0.25, -1.0]);
        assert_eq!(output[5], [1., -0.5]);
        assert!(output[..4]
            .iter()
            .chain(&output[6..])
            .all(|x| *x == [0.; 2]));
        assert!(Route::new(2, 0, false, 2, 2, true).is_err());
        assert!(Route::new(0, 1, false, 2, 2, true).is_err());
        let mono = Route::new(0, 1, false, 0, 3, false).unwrap();
        let mut dst = [0.; 1];
        mono.write(2, &mut dst, &[1.], &[-0.5]);
        assert_eq!(dst, [0.25]);
    }
}
