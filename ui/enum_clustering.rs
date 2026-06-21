fn main() {}

enum State {
    Active { counter: std::sync::atomic::AtomicUsize, flag: std::sync::atomic::AtomicBool },
    Idle,
}
