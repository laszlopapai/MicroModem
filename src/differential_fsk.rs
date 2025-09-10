use std::f32::consts::PI;

pub struct DiffFskEncoder {
    sample_rate: u32,
    samples_per_symbol: usize,
    tones: Vec<f32>,
    current_tone: Option<usize>,
    amp: f32,
}

impl DiffFskEncoder {
    pub fn new(sample_rate: u32, freqs: Vec<f32>, sym_ms: f32, amp: f32) -> Self {
        let sym_samples = ((sym_ms / 1000.0) * sample_rate as f32).round() as usize;
        Self { sample_rate, samples_per_symbol: sym_samples, tones: freqs, current_tone: None, amp }
    }

    pub fn with_symbol_count_range(
        sample_rate: u32,
        num_symbols: usize,
        sym_ms: f32,
        amp: f32,
        min_freq: f32,
        max_freq: f32,
    ) -> Self {
        assert!(num_symbols >= 2, "Need at least 2 symbols");
        assert!(max_freq > min_freq, "max_freq must be greater than min_freq");

        let step = (max_freq - min_freq) / (num_symbols as f32 - 1.0);
        let tones: Vec<f32> = (0..num_symbols).map(|i| min_freq + i as f32 * step).collect();

        Self::new(sample_rate, tones, sym_ms, amp)
    }

    pub fn encode_byte(&mut self, byte: u8) -> (Vec<f32>, Vec<u8>) {
        let base = self.tones.len() - 1;
        let num_syms = self.symbols_per_byte();
        let mut symbols = Vec::with_capacity(num_syms);
        let mut value = byte;

        // generate symbols least-significant first
        for _ in 0..num_syms {
            let sym = (value % base as u8) as u8;
            symbols.push(sym);
            value /= base as u8;
        }

        // pad remaining symbols if byte is smaller
        while symbols.len() < num_syms {
            symbols.push(0);
        }

        let mut samples = Vec::new();
        for &s in &symbols {
            samples.extend(self.encode_symbol(s));
        }

        (samples, symbols)
    }

    /// Number of symbols required to encode a single byte
    fn symbols_per_byte(&self) -> usize {
        let base = (self.tones.len() - 1) as f32;
        (8.0 / base.log2()).ceil() as usize
    }

    /// Map integer value -> next tone (excludes current)
    fn map_value_to_next(&self, v: u8, cur: usize) -> usize {
        let n = self.tones.len();
        let mut k = v as usize % (n - 1);
        if k >= cur { k += 1; }
        k
    }

    pub fn encode_symbol(&mut self, v: u8) -> Vec<f32> {
        if self.current_tone.is_none() {
            self.current_tone = Some(0);
        }

        let next = self.map_value_to_next(v, self.current_tone.unwrap());
        let half = self.samples_per_symbol / 2;

        let mut out = self.generate_tone(self.current_tone.unwrap(), half);
        out.extend(self.generate_tone(next, self.samples_per_symbol - half));

        self.current_tone = Some(next);
        out
    }

    /// Generate a single pure tone for the given frequency index and sample length
    pub fn generate_tone(&self, freq_index: usize, duration_samples: usize) -> Vec<f32> {
        let sr = self.sample_rate as f32;
        let freq = self.tones[freq_index];

        // fade length = 10ms or 10% of duration, whichever is smaller
        let fade_len = ((0.01 * sr) as usize).min(duration_samples / 10);

        (0..duration_samples)
            .map(|i| {
                let t = i as f32 / sr;
                let mut sample = (2.0 * PI * freq * t).sin() * self.amp;

                // Apply fade in/out
                if i < fade_len {
                    sample *= i as f32 / fade_len as f32;
                } else if i > duration_samples - fade_len {
                    sample *= (duration_samples - i) as f32 / fade_len as f32;
                }

                sample
            })
            .collect()
    }
}


fn goertzel_power(chunk: &[f32], target_hz: f32, sample_rate: u32) -> f32 {
    let n = chunk.len();
    if n == 0 { return 0.0; }
    let k = (0.5 + (n as f32 * target_hz / sample_rate as f32)) as usize;
    let w = 2.0 * PI * (k as f32) / (n as f32);
    let coeff = 2.0 * w.cos();
    let mut s0 = 0.0;
    let mut s1 = 0.0;
    let mut s2 = 0.0;
    for &x in chunk {
        s0 = x + coeff * s1 - s2;
        s2 = s1;
        s1 = s0;
    }
    s1*s1 + s2*s2 - coeff*s1*s2
}


pub struct DiffFskDecoder {
    sample_rate: u32,
    samples_per_symbol: usize,
    tones: Vec<f32>,
    missed_samples: usize,
    last_tone: Option<usize>,
    sample_buffer: Vec<f32>,
    last_byte: u8,
    last_byte_symbol: usize,
}

impl DiffFskDecoder {
    pub fn new(sample_rate: u32, freqs: Vec<f32>, sym_ms: f32) -> Self {
        let sym_samples = ((sym_ms / 1000.0) * sample_rate as f32).round() as usize;
        Self { sample_rate, samples_per_symbol: sym_samples, tones: freqs, last_tone: None, sample_buffer: Vec::with_capacity(sym_samples * 2), missed_samples: 0, last_byte: 0, last_byte_symbol: 0 }
    }

    pub fn with_symbol_count_range(
        sample_rate: u32,
        num_symbols: usize,
        sym_ms: f32,
        min_freq: f32,
        max_freq: f32,
    ) -> Self {
        assert!(num_symbols >= 2, "Need at least 2 symbols");
        assert!(max_freq > min_freq, "max_freq must be greater than min_freq");

        let step = (max_freq - min_freq) / (num_symbols as f32 - 1.0);
        let freqs: Vec<f32> = (0..num_symbols).map(|i| min_freq + i as f32 * step).collect();

        Self::new(sample_rate, freqs, sym_ms)
    }
    
    pub fn decode_bytes(&mut self, buf: &[f32]) -> (Vec<u8>, Vec<u8>) {
        let symbols = self.push_samples(buf);
        if symbols.is_empty() {
            return (Vec::new(), Vec::new());
        }

        let base = self.tones.len() - 1;
        let num_syms_per_byte = ((8.0 / (base as f32).log2()).ceil() as usize).max(1);

        let mut bytes = Vec::new();

        for &s in symbols.iter() {            
            let mult = (base as u8).wrapping_pow(self.last_byte_symbol as u32);
            self.last_byte = self.last_byte.wrapping_add(s.wrapping_mul(mult));
            self.last_byte_symbol = (self.last_byte_symbol + 1) % num_syms_per_byte;

            if self.last_byte_symbol == 0 {
                // completed a byte
                bytes.push(self.last_byte);
                self.last_byte = 0;
            }
        }

        (bytes, symbols)
    }

    pub fn detect_tone(&self, chunk: &[f32]) -> Option<usize> {
        if chunk.is_empty() {
            return None;
        }

        let avg_power: f32 = chunk.iter().map(|x| x.abs()).sum::<f32>() / chunk.len() as f32;

        if avg_power < 0.001 {
            return None;
        }

        let mut first_i = 0;
        let mut first_p = 0.0;
        let mut second_p = 0.0;

        for (i, &f) in self.tones.iter().enumerate() {
            let p = goertzel_power(chunk, f, self.sample_rate);
            if p > first_p {
                second_p = first_p;
                first_p = p;
                first_i = i;
            } else if p > second_p {
                second_p = p;
            }
        }

        if first_p > second_p * 10.0 && first_p > second_p + 10.0 {
            Some(first_i)
        } else {
            None
        }
    }

    pub fn decode_symbols(&self, buf: &[f32]) -> Vec<u8> {
        let mut values = Vec::new();
        let half = self.samples_per_symbol / 2;
        let mut pos = 0;

        while pos + self.samples_per_symbol <= buf.len() {
            let mid = pos + half;
            let a = &buf[pos..mid];
            let b = &buf[mid..(pos + self.samples_per_symbol)];
            pos += self.samples_per_symbol;

            let ia = self.detect_tone(a);
            let ib = self.detect_tone(b);

            match (ia, ib) {
                (Some(ia), Some(ib)) if ia != ib => {
                    let mut v = ib;
                    if ib > ia {
                        v -= 1;
                    }
                    values.push(v as u8);
                }
                _ => {
                    // silence or no valid transition → skip
                }
            }
        }
        values
    }

    pub fn push_samples(&mut self, new_samples: &[f32]) -> Vec<u8> {
        self.sample_buffer.extend_from_slice(new_samples);

        let mut values = Vec::new();
        let half = self.samples_per_symbol / 2;

        while self.sample_buffer.len() >= half {
            let tone = &self.sample_buffer[..half];
            let cur_tone: Option<usize> = self.detect_tone(tone);


            if (self.last_tone != cur_tone) {

                if cur_tone.is_some() && self.last_tone.is_some() {
                    let mut v = cur_tone.unwrap();
                    if cur_tone > self.last_tone {
                        v -= 1;
                    }
                    values.push(v as u8);

                }
                if cur_tone.is_none() {
                    self.missed_samples += 1;
                }
            }

            if cur_tone.is_some() || self.missed_samples > 2 {
                self.last_tone = cur_tone;
                self.missed_samples = 0;
            }

            self.sample_buffer.drain(..half);
        }

        values
    }
}


#[cfg(test)]
mod tests {
    use std::cmp::min;

    use super::*;

    #[test]
    fn test_fsk_roundtrip() {
        let sample_rate = 44100u32;
        let freqs = vec![1200.0, 1500.0, 1800.0, 2100.0];
        let sym_ms = 50.0;

        let mut enc = DiffFskEncoder::new(sample_rate, freqs.clone(), sym_ms, 0.8);
        let dec = DiffFskDecoder::new(sample_rate, freqs.clone(), sym_ms);

        //let values = b"Hello, world! Test data stream.".to_vec();
        let values: Vec<u8> = vec![0, 1, 2, 1, 0, 2, 1];
        let mut samples = Vec::new();
        for &v in &values {
            samples.extend(enc.encode_symbol(v));
        }

        let decoded = dec.decode_symbols(&samples);
        assert_eq!(decoded, values);
    }

    #[test]
    fn test_single_symbol_recognition() {
        let sample_rate = 44100u32;
        let freqs = vec![1200.0, 1500.0, 1800.0];
        let sym_ms = 40.0;

        let mut enc = DiffFskEncoder::new(sample_rate, freqs.clone(), sym_ms, 0.9);
        let dec = DiffFskDecoder::new(sample_rate, freqs.clone(), sym_ms);

        // Encode symbol "1" (meaning: transition from current to next)
        let samples = enc.encode_symbol(1);
        let decoded = dec.decode_symbols(&samples);
        assert_eq!(decoded, vec![1]);
    }

    #[test]
    fn test_generate_tone() {
        let sample_rate = 44100u32;
        let freqs = vec![1000.0, 2000.0];
        let sym_ms = 40.0;
        let enc = DiffFskEncoder::new(sample_rate, freqs.clone(), sym_ms, 0.8);

        // generate 100 samples of 1000 Hz
        let sig = enc.generate_tone(0, 100);
        assert_eq!(sig.len(), 100);

        // generate 200 samples of 2000 Hz
        let sig2 = enc.generate_tone(1, 200);
        assert_eq!(sig2.len(), 200);

        let dec = DiffFskDecoder::new(sample_rate, freqs.clone(), sym_ms);

        assert_eq!(dec.detect_tone(&sig).unwrap(), 0);
        assert_eq!(dec.detect_tone(&sig2).unwrap(), 1);
    }

    #[test]
    fn empty_tone() {
        let sample_rate = 44100u32;
        let freqs = vec![1000.0, 2000.0];
        let sym_ms = 40.0;

        let dec = DiffFskDecoder::new(sample_rate, freqs.clone(), sym_ms);

        let sig = [0.0; 100];
        assert_eq!(dec.detect_tone(&sig), None);
    }
    
    #[test]
    fn test_fsk_byte_roundtrip() {
        let sample_rate = 44100u32;
        let sym_ms = 50.0;

        //TODO: For large symbol counts eg.: 32 doesn't work
        let mut enc = DiffFskEncoder::with_symbol_count_range(sample_rate, 16, sym_ms, 0.8, 1000.0, 2000.0);
        let mut dec = DiffFskDecoder::with_symbol_count_range(sample_rate, 16, sym_ms, 1000.0, 2000.0);

        let values = b"Hello, world! Test data stream.".to_vec();
        let mut samples = Vec::new();
        let mut symbols = Vec::new();
        for &v in &values {
            let (s, sym) = enc.encode_byte(v);
            samples.extend(s);
            symbols.extend(sym);
        }

        let decoded_symbols = dec.decode_symbols(&samples);
        assert_eq!(decoded_symbols, symbols);
        println!("Encoded symbols: {:?}", symbols);
        println!("Decoded symbols: {:?}", decoded_symbols);

        let decoded_bytes = dec.decode_bytes(&samples).0;
        assert_eq!(decoded_bytes, values);
        println!("Encoded data: {:?}", values);
        println!("Decoded data: {:?}", decoded_bytes);

        //assert_eq!(1, 2);
        
    }
    
    #[test]
    fn test_fsk_byte_roundtrip_gap() {
        const SAMPLE_RATE: usize = 44100; // Hz
        let sym_ms = 50.0;

        //TODO: For large symbol counts eg.: 32 doesn't work
        let mut enc = DiffFskEncoder::with_symbol_count_range(SAMPLE_RATE.try_into().unwrap(), 16, sym_ms, 0.8, 1000.0, 2000.0);
        let mut dec = DiffFskDecoder::with_symbol_count_range(SAMPLE_RATE.try_into().unwrap(), 16, sym_ms, 1000.0, 2000.0);

        let values = b"Hello, world! Test data stream.".to_vec();
        let mut samples = Vec::new();
        let mut symbols = Vec::new();
        for (i, &v) in values.iter().enumerate() {
            let (s, sym) = enc.encode_byte(v);
            samples.extend(s);
            symbols.extend(sym);

            print!("{} ", v);
            if i == 12 {
                print!("<GAP> ");
                samples.extend([0.0; SAMPLE_RATE]);
            }
        }
        println!();

        let decoded_symbols = dec.decode_symbols(&samples);
        assert_eq!(decoded_symbols, symbols);
        println!("Encoded symbols: {:?}", symbols);
        println!("Decoded symbols: {:?}", decoded_symbols);

        let decoded_bytes = dec.decode_bytes(&samples).0;
        assert_eq!(decoded_bytes, values);
        println!("Encoded data: {:?}", values);
        println!("Decoded data: {:?}", decoded_bytes); 

        //assert_eq!(1, 2);

    }
    
    #[test]
    fn test_fsk_byte_roundtrip_fragmented() {
        let sample_rate = 44100u32;
        let sym_ms = 50.0;

        //TODO: For large symbol counts eg.: 32 doesn't work
        let mut enc = DiffFskEncoder::with_symbol_count_range(sample_rate, 16, sym_ms, 0.8, 1000.0, 2000.0);
        let mut dec = DiffFskDecoder::with_symbol_count_range(sample_rate, 16, sym_ms, 1000.0, 2000.0);

        let values = b"Hello, world! Test data stream.".to_vec();
        let fragmentation = [100, 22000, 2000];

        let mut samples = Vec::new();
        let mut symbols = Vec::new();
        for &v in &values {
            let (s, sym) = enc.encode_byte(v);
            samples.extend(s);
            symbols.extend(sym);
        }


        let mut decoded_symbols = Vec::new();
        let mut decoded_bytes = Vec::new();

        let mut fragmentation_id = 0;
        let mut pos = 0;
        while pos < samples.len() {

            let end = min(pos + fragmentation[fragmentation_id], samples.len());
            let data = dec.decode_bytes(&samples[pos..end]);
            decoded_symbols.extend(data.1);
            decoded_bytes.extend(data.0);

            //println!("Fragment {:?}: samples {}..{} / {}", end - pos, pos, end, samples.len());

            pos = end;
            fragmentation_id = (fragmentation_id + 1) % fragmentation.len();
        }


        assert_eq!(decoded_symbols, symbols);
        println!("Symbols: {:?}", symbols);

        assert_eq!(decoded_bytes, values);
        println!("Encoded data: {:?}", values);
        println!("Decoded data: {:?}", decoded_bytes);

        //assert_eq!(1, 2);
        
    }
}
