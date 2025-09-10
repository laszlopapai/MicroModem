use clap::{Parser, Subcommand};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::sync::{Arc, Mutex};

mod differential_fsk;

#[derive(Parser)]
#[command(name = "audio_fsk")]
#[command(about = "Simple audio FSK TX/RX", long_about = None)]
struct Cli {
    #[command(subcommand)]
    mode: Mode,
}

#[derive(Subcommand)]
enum Mode {
    Tx { text: String },
    Rx,
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cli = Cli::parse();

    let num_symbols = 8;
    let sym_ms = 10.0;

    match cli.mode {
        Mode::Tx { text } => {
            let host = cpal::default_host();
            host.output_devices()?.for_each(|d| {
                println!("Found output device: {}", d.name().unwrap());
            });
            let device = host.default_output_device().expect("no output device available");
            let config = device.default_output_config()?.config();
            let sample_rate = config.sample_rate.0;
            println!("Sample rate: {}", sample_rate);

            let mut encoder = differential_fsk::DiffFskEncoder::with_symbol_count_range(
                sample_rate,
                num_symbols,
                sym_ms,
                0.5,
                1000.0,
                4000.0,
            );

            // Encode whole text to samples
            let mut samples = Vec::new();
            for b in text.bytes() {
                let (s, _) = encoder.encode_byte(b);
                samples.extend(s);
            }
            let mut pos = 0;
            let total = samples.len();

            let stream = device.build_output_stream(
                &config,
                move |data: &mut [f32], _| {
                    for frame in data.chunks_mut(config.channels as usize) {
                        let sample = if pos < samples.len() {
                            samples[pos]
                        } else {
                            0.0
                        };
                        for ch in frame.iter_mut() {
                            *ch = sample; // same for L/R
                        }
                        pos += 1;
                    }
                },
                move |err| eprintln!("output error: {err}"),
                None,
            )?;

            println!("TX: Sending \"{}\"", text);
            stream.play()?;

            // block until finished
            std::thread::sleep(std::time::Duration::from_millis(
                (1000.0 * total as f32 / sample_rate as f32) as u64 + 500,
            ));
        }

        Mode::Rx => {
            let host = cpal::default_host();
            let device = host.default_input_device().expect("no input device available");
            let config = device.default_input_config()?.config();
            let sample_rate = config.sample_rate.0;
            println!("Sample rate: {}", sample_rate);

            let decoder = Arc::new(Mutex::new(differential_fsk::DiffFskDecoder::with_symbol_count_range(
                sample_rate,
                num_symbols,
                sym_ms,
                1000.0,
                4000.0,
            )));

            let buf = Arc::new(Mutex::new(Vec::<f32>::new()));
            let buf_for_cb = buf.clone();
            let dec_for_cb = decoder.clone();
            let channels = config.channels as usize;

            let stream = device.build_input_stream(
                &config,
                move |data: &[f32], _| {
                    let mut buf = buf_for_cb.lock().unwrap();
                    for frame in data.chunks(channels) {
                        let sample = frame.iter().copied().sum::<f32>() / channels as f32;
                        buf.push(sample);                        
                    }
                    let mut dec = dec_for_cb.lock().unwrap();

                    let bytes = dec.decode_bytes(&buf);
                    if !bytes.0.is_empty() {
                        for b in bytes.0 {
                            print!("{}", b as char);
                        }
                        std::io::Write::flush(&mut std::io::stdout()).ok();
                    }
                    buf.clear();
                },
                move |err| eprintln!("input error: {err}"),
                None,
            )?;

            println!("RX: Listening... (Ctrl+C to stop)");
            stream.play()?;

            loop {
                std::thread::sleep(std::time::Duration::from_secs(1));
            }
        }
    }

    Ok(())
}
