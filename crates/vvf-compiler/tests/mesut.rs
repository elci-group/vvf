#![cfg(feature = "mesut")]
use vvf_compiler::{compile_cancellable, CompileOptions};
use vvf_core::{Error, Limits, Video};
use vvf_execution::CancellationToken;

#[test]
fn cancellation_is_checked_before_fitting_and_does_not_poison_reuse() {
    let source = Video {
        width: 64,
        height: 32,
        timebase_num: 1,
        timebase_den: 24,
        frames: vec![vec![[40, 50, 60]; 2048]; 12],
    };
    let token = CancellationToken::new();
    token.cancel();
    assert!(matches!(
        compile_cancellable(
            &source,
            &CompileOptions::default(),
            &Limits::default(),
            token
        ),
        Err(Error::Limit(_))
    ));
    assert!(compile_cancellable(
        &source,
        &CompileOptions::default(),
        &Limits::default(),
        CancellationToken::new()
    )
    .is_ok());
}
