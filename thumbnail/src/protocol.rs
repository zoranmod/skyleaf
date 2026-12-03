// The only shared state between the shell host and the disposable renderer.
pub const CLSID: u128 = 0xb971c38a_ff20_46a7_93b4_a19cee440059;
pub const MAX_EDGE: u32 = 2048;
pub const MAX_INPUT: u64 = 48 * 1024 * 1024;
pub const PACKET: usize = 64 * 1024;
pub const PIXELS: usize = 16 + PACKET;
pub const DEADLINE_MS: u32 = 1700;
pub const JOB_MEMORY: usize = 224 * 1024 * 1024;
pub fn map_len(edge: u32) -> Option<usize> {
    (1..=MAX_EDGE)
        .contains(&edge)
        .then(|| PIXELS + edge as usize * edge as usize * 4)
}
