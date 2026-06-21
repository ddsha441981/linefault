fn main() {}

#[repr(packed)]
struct Bad {
    a: u8,
    c: std::sync::atomic::AtomicUsize,
}
