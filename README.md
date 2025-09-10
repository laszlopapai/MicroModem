# MicroModem

MicroModem is a lightweight software modem written in Rust.  
It encodes binary data into audio tones and decodes audio back into binary, enabling data transmission over speakers and microphones.  
This project can be used for experimenting with **acoustic data transfer**, digital signal processing (DSP), or building offline communication channels without traditional networking.

---

## How It Works

1. **Encoding**
   - Each symbol (piece of data) is represented by a transition between two tones.  
   - A byte is split into multiple symbols and transmitted as a sequence of tones.  
   - Every tone has a fixed length (e.g. 40 ms) and is generated as a sine wave.  
   - Fading is applied at tone boundaries for smooth playback.

2. **Decoding**
   - The audio stream is divided into symbol windows.  
   - Each half of a symbol is analyzed using the **Goertzel algorithm** to measure tone power.  
   - Valid transitions between tones are mapped back to data symbols.

3. **Synchronization & Robustness**
   - Manchester-like encoding ensures the stream cannot loose sync.  
   - Optional checksum or preamble can be added for error detection (future work).  

---

## Practical Use

- **Testing with Virtual Audio Cable**  
  You can connect transmitter and receiver in software using [VB-Audio Virtual Cable](https://vb-audio.com/Cable/) or similar loopback devices.  
  This allows development and testing without sending audio over the air.

## Example Usage
cargo run -- rx
cargo run -- tx "Hello world!"
