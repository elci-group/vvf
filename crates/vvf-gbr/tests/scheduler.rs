use vvf_gbr::scheduler::{Estimate, Issue, Obligation, TaskState};

fn ready() -> Estimate {
    Estimate {
        now_ns: 10,
        deadline_ns: 100,
        completion_ns: 40,
        verification_ns: 10,
        conventional_ns: 30,
        margin_ns: 9,
        dependencies_ready: true,
    }
}

fn message<T: std::fmt::Debug>(result: Result<T, vvf_gbr::Error>) -> String {
    result.expect_err("expected schedule error").to_string()
}

#[test]
fn a_missed_estimate_or_disabled_providers_withhold_issue() {
    let mut missed = Obligation::pending();
    let issue = missed
        .consider(
            true,
            Estimate {
                margin_ns: 10,
                ..ready()
            },
        )
        .expect("withhold");
    assert_eq!(issue, Issue::Withheld);
    assert_eq!(missed.state(), TaskState::Unassigned);
    assert!(missed.is_open());

    let mut disabled = Obligation::pending();
    let issue = disabled.consider(false, ready()).expect("providers off");
    assert_eq!(issue, Issue::Withheld);
    assert_eq!(disabled.state(), TaskState::Unassigned);
    assert!(disabled.is_open());
}

#[test]
fn only_the_admitted_label_closes_the_obligation() {
    let mut task = Obligation::pending();
    assert_eq!(
        task.consider(true, ready()).expect("issue"),
        Issue::Speculative
    );
    assert_eq!(task.state(), TaskState::Speculative);
    assert!(task.is_open());
    task.receive().expect("receive");
    assert!(task.is_open());
    task.begin_validation().expect("validate");
    assert!(task.is_open());
    task.begin_execution().expect("execute");
    assert!(task.is_open());
    task.mark_verified().expect("verified label");
    assert!(task.is_open());
    assert_eq!(task.state(), TaskState::Verified);
    task.mark_admitted().expect("admitted label");
    assert_eq!(task.state(), TaskState::Admitted);
    assert!(!task.is_open());
}

#[test]
fn reject_supersede_and_expire_leave_the_obligation_open() {
    let mut rejected = Obligation::pending();
    rejected.consider(true, ready()).expect("issue");
    rejected.reject().expect("reject");
    assert_eq!(rejected.state(), TaskState::Rejected);
    assert!(rejected.is_open());
    assert!(message(rejected.mark_admitted()).contains("GBR schedule"));

    let mut replaced = Obligation::pending();
    replaced.consider(true, ready()).expect("issue");
    replaced.receive().expect("receive");
    replaced.supersede().expect("supersede");
    assert_eq!(replaced.state(), TaskState::Superseded);
    assert!(replaced.is_open());

    let mut expired = Obligation::pending();
    expired.expire().expect("expire before issue");
    assert_eq!(expired.state(), TaskState::Expired);
    assert!(expired.is_open());
}

#[test]
fn skipping_a_label_or_leaving_a_terminal_state_is_rejected() {
    let mut task = Obligation::pending();
    assert!(message(task.receive()).contains("GBR schedule"));
    assert!(message(task.reject()).contains("GBR schedule"));
    task.consider(true, ready()).expect("issue");
    assert!(message(task.consider(true, ready())).contains("GBR schedule"));
    assert_eq!(task.state(), TaskState::Speculative);
    assert!(task.is_open());

    let mut admitted = Obligation::pending();
    admitted.consider(true, ready()).expect("issue");
    admitted.receive().expect("receive");
    admitted.begin_validation().expect("validate");
    admitted.begin_execution().expect("execute");
    admitted.mark_verified().expect("verified");
    admitted.mark_admitted().expect("admitted");
    assert!(message(admitted.supersede()).contains("GBR schedule"));
    assert!(message(admitted.expire()).contains("GBR schedule"));
    assert!(!admitted.is_open());
}
