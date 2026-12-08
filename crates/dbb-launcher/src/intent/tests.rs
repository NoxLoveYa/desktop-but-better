use super::Power;

#[test]
fn arms_first_for_each_power() {
    assert!(!Power::Lock.arms_first());
    assert!(!Power::Sleep.arms_first());
    assert!(Power::SignOut.arms_first());
    assert!(Power::Restart.arms_first());
    assert!(Power::ShutDown.arms_first());
    assert!(Power::UpdateRestart.arms_first());
    assert!(Power::UpdateShutDown.arms_first());
}
