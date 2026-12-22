use crate::{Error, Format, Result};
use std::io::Cursor;
use symphonia::core::{
    audio::SampleBuffer,
    codecs::{DecoderOptions, CODEC_TYPE_NULL},
    errors::Error as SymError,
    formats::FormatOptions,
    io::MediaSourceStream,
    meta::MetadataOptions,
    probe::Hint,
};

struct Pcm {
    sample_rate: u32,
    channels: u16,
    /// Muestras de 16 bits entrelazadas.
    samples: Vec<i16>,
}

pub(crate) fn convert(input: &[u8], from: Format, to: Format) -> Result<Vec<u8>> {
    let pcm = decode(input, from)?;
    match to.ext() {
        "wav" => encode_wav(&pcm),
        "flac" => encode_flac(&pcm),
        _ => unreachable!("codificador de audio no soportado"),
    }
}

fn decode(input: &[u8], from: Format) -> Result<Pcm> {
    let err = |m: String| Error::decode(from, m);

    let mss = MediaSourceStream::new(Box::new(Cursor::new(input.to_vec())), Default::default());
    let mut hint = Hint::new();
    hint.with_extension(from.ext());

    let probed = symphonia::default::get_probe()
        .format(
            &hint,
            mss,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(|e| err(e.to_string()))?;
    let mut reader = probed.format;

    let track = reader
        .tracks()
        .iter()
        .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
        .ok_or_else(|| err("no hay pistas de audio".into()))?;
    let track_id = track.id;
    let params = track.codec_params.clone();
    let mut decoder = symphonia::default::get_codecs()
        .make(&params, &DecoderOptions::default())
        .map_err(|e| err(e.to_string()))?;

    let mut samples = Vec::new();
    let mut sample_rate = params.sample_rate.unwrap_or(0);
    let mut channels = params.channels.map(|c| c.count() as u16).unwrap_or(0);

    loop {
        let packet = match reader.next_packet() {
            Ok(p) => p,
            Err(SymError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(SymError::ResetRequired) => break,
            Err(e) => return Err(err(e.to_string())),
        };
        if packet.track_id() != track_id {
            continue;
        }
        match decoder.decode(&packet) {
            Ok(decoded) => {
                let spec = *decoded.spec();
                sample_rate = spec.rate;
                channels = spec.channels.count() as u16;
                let mut buf = SampleBuffer::<i16>::new(decoded.capacity() as u64, spec);
                buf.copy_interleaved_ref(decoded);
                samples.extend_from_slice(buf.samples());
            }
            // Paquete corrupto: se omite y se continúa.
            Err(SymError::DecodeError(_)) => continue,
            Err(e) => return Err(err(e.to_string())),
        }
    }

    // Algunos codificadores rellenan el último bloque con ceros; la cabecera
    // indica la duración real.
    if let Some(frames) = params.n_frames {
        samples.truncate(frames as usize * channels.max(1) as usize);
    }

    if samples.is_empty() || sample_rate == 0 || channels == 0 {
        return Err(err("no se pudo decodificar ningún audio".into()));
    }
    Ok(Pcm {
        sample_rate,
        channels,
        samples,
    })
}

fn encode_wav(pcm: &Pcm) -> Result<Vec<u8>> {
    let spec = hound::WavSpec {
        channels: pcm.channels,
        sample_rate: pcm.sample_rate,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut w = hound::WavWriter::new(&mut cursor, spec)
            .map_err(|e| Error::encode(to_fmt("wav"), e))?;
        for &s in &pcm.samples {
            w.write_sample(s)
                .map_err(|e| Error::encode(to_fmt("wav"), e))?;
        }
        w.finalize().map_err(|e| Error::encode(to_fmt("wav"), e))?;
    }
    Ok(cursor.into_inner())
}

fn encode_flac(pcm: &Pcm) -> Result<Vec<u8>> {
    use flacenc::{component::BitRepr, config, error::Verify, source::MemSource};

    let e = |m: String| Error::encode(to_fmt("flac"), m);
    let config = config::Encoder::default()
        .into_verified()
        .map_err(|(_, err)| e(format!("{err:?}")))?;
    let samples: Vec<i32> = pcm.samples.iter().map(|&s| s as i32).collect();
    let source = MemSource::from_samples(
        &samples,
        pcm.channels as usize,
        16,
        pcm.sample_rate as usize,
    );
    let stream = flacenc::encode_with_fixed_block_size(&config, source, config.block_size)
        .map_err(|err| e(format!("{err:?}")))?;
    let mut sink = flacenc::bitsink::ByteSink::new();
    stream
        .write(&mut sink)
        .map_err(|err| e(format!("{err:?}")))?;
    Ok(sink.as_slice().to_vec())
}

fn to_fmt(ext: &str) -> Format {
    Format::from_extension(ext).expect("formato del catálogo")
}
