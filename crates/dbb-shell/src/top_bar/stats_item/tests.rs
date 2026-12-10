use super::*;

fn on() -> TopBar {
    TopBar {
        stats: true,
        stats_cpu: true,
        stats_ram: false,
        stats_gpu: true,
        stats_gpu_temp: true,
        stats_net: false,
        ..TopBar::default()
    }
}

fn info() -> Info {
    Info {
        available: true,
        gpu_load: Support::Yes,
        gpu_temp: Support::Yes,
        ..Info::default()
    }
}

fn shown() -> Shown {
    Shown {
        cpu: Some(12),
        ram: Some(41),
        gpu: Some(40),
        temp_c: Some(62),
        net: Some(("1.2M".into(), "80K".into())),
    }
}

fn labels(i: &StatsInputs) -> Vec<&str> {
    i.segments.iter().map(|s| s.label.as_str()).collect()
}

fn values(i: &StatsInputs) -> Vec<&str> {
    i.segments.iter().map(|s| s.value.as_str()).collect()
}

#[test]
fn the_default_values_are_cpu_gpu_and_the_temperature() {
    let i = inputs(&on(), &shown(), &info()).unwrap();
    assert_eq!(labels(&i), ["CPU", "GPU", ""]);
    assert_eq!(values(&i), ["12%", "40%", "62°"]);
}

#[test]
fn all_five_values_come_in_their_order() {
    let top = TopBar {
        stats_ram: true,
        stats_net: true,
        ..on()
    };
    let i = inputs(&top, &shown(), &info()).unwrap();
    assert_eq!(labels(&i), ["CPU", "RAM", "GPU", "", ""]);
    assert_eq!(values(&i), ["12%", "41%", "40%", "62°", "↓1.2M ↑80K"]);
}

#[test]
fn the_setting_off_or_no_value_on_or_a_failed_worker_gives_no_item() {
    assert_eq!(
        inputs(
            &TopBar {
                stats: false,
                ..on()
            },
            &shown(),
            &info()
        ),
        None
    );
    let none = TopBar {
        stats_cpu: false,
        stats_gpu: false,
        stats_gpu_temp: false,
        ..on()
    };
    assert_eq!(inputs(&none, &shown(), &info()), None);
    let failed = Info {
        available: false,
        ..info()
    };
    assert_eq!(inputs(&on(), &shown(), &failed), None);
}

#[test]
fn a_source_the_gpu_does_not_give_is_left_out() {
    let no_temp = Info {
        gpu_temp: Support::No,
        ..info()
    };
    let i = inputs(&on(), &shown(), &no_temp).unwrap();
    assert_eq!(labels(&i), ["CPU", "GPU"]);
    let no_gpu = Info {
        gpu_load: Support::No,
        gpu_temp: Support::No,
        ..info()
    };
    let i = inputs(&on(), &shown(), &no_gpu).unwrap();
    assert_eq!(labels(&i), ["CPU"]);
    // Nothing else is left: the item goes.
    let only_gpu = TopBar {
        stats_cpu: false,
        ..on()
    };
    assert_eq!(inputs(&only_gpu, &shown(), &no_gpu), None);
}

#[test]
fn a_value_not_read_yet_shows_a_dash_in_the_same_cell() {
    let i = inputs(&on(), &Shown::default(), &info()).unwrap();
    assert_eq!(values(&i), ["–", "–", "–"]);
    let read = inputs(&on(), &shown(), &info()).unwrap();
    let widest =
        |i: &StatsInputs| -> Vec<String> { i.segments.iter().map(|s| s.widest.clone()).collect() };
    assert_eq!(
        widest(&i),
        widest(&read),
        "the cell does not depend on the value"
    );
    assert_eq!(widest(&read), ["100%", "100%", "100°"]);
}
