/// Linear resampler (DI files and IRs to the engine rate, live input when rates differ).
pub fn resample(x: &[f32], from: f32, to: f32) -> Vec<f32> {
    if (from - to).abs() < 1.0 || x.is_empty() {
        return x.to_vec();
    }
    let ratio = from / to;
    let n = (x.len() as f32 / ratio) as usize;
    (0..n)
        .map(|i| {
            let p = i as f32 * ratio;
            let i0 = p.floor() as usize;
            let fr = p - p.floor();
            x[i0.min(x.len() - 1)] * (1.0 - fr) + x[(i0 + 1).min(x.len() - 1)] * fr
        })
        .collect()
}

/// Decode an audio file (wav/flac/mp3/ogg) to mono f32.
pub fn decode_file(path: &str) -> Result<(Vec<f32>, u32), String> {
    let f = std::fs::File::open(path).map_err(|e| e.to_string())?;
    decode_stream(
        Box::new(f),
        std::path::Path::new(path)
            .extension()
            .and_then(|x| x.to_str())
            .map(|s| s.to_string()),
    )
}
pub fn decode_bytes(bytes: Vec<u8>, ext: Option<String>) -> Result<(Vec<f32>, u32), String> {
    decode_stream(Box::new(std::io::Cursor::new(bytes)), ext)
}
fn decode_stream(
    src: Box<dyn symphonia::core::io::MediaSource>,
    ext: Option<String>,
) -> Result<(Vec<f32>, u32), String> {
    use symphonia::core::{
        audio::SampleBuffer, codecs::DecoderOptions, formats::FormatOptions, io::MediaSourceStream,
        meta::MetadataOptions, probe::Hint,
    };
    let mss = MediaSourceStream::new(src, Default::default());
    let mut hint = Hint::new();
    if let Some(e) = ext.as_deref() {
        hint.with_extension(e);
    }
    let probed = symphonia::default::get_probe()
        .format(
            &hint,
            mss,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(|e| e.to_string())?;
    let mut fmt = probed.format;
    let track = fmt.default_track().ok_or("no audio track")?.clone();
    let sr = track.codec_params.sample_rate.unwrap_or(48000);
    let mut dec = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(|e| e.to_string())?;
    let mut out = vec![];
    while let Ok(pkt) = fmt.next_packet() {
        if pkt.track_id() != track.id {
            continue;
        }
        let Ok(buf) = dec.decode(&pkt) else { continue };
        let spec = *buf.spec();
        let ch = spec.channels.count().max(1);
        let mut sb = SampleBuffer::<f32>::new(buf.capacity() as u64, spec);
        sb.copy_interleaved_ref(buf);
        for fr in sb.samples().chunks(ch) {
            out.push(fr.iter().sum::<f32>() / ch as f32);
        }
    }
    Ok((out, sr))
}
