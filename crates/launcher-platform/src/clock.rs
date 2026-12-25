use std::time::Duration;
use windows_sys::Win32::System::WindowsProgramming::QueryUnbiasedInterruptTime;

/// Time since Windows started, without the time asleep. It does not follow the date.
pub fn awake() -> Duration {
    let mut units = 0;
    // It fails only without a place for the answer.
    unsafe { QueryUnbiasedInterruptTime(&mut units) };
    Duration::from_nanos(units * 100)
}

#[test]
fn it_follows_the_time_that_passes() {
    let (start, clock) = (awake(), std::time::Instant::now());
    std::thread::sleep(Duration::from_millis(300));
    let (passed, expected) = (awake() - start, clock.elapsed());
    assert!(passed.abs_diff(expected) < Duration::from_millis(50));
}
