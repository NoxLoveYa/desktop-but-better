use std::{
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    thread,
};

use super::{
    pool::{park_into, take_from, Device, Pool, Shared, MAX_PARKED},
    registry::{Handle, Notify},
    *,
};

const A: AdapterKey = (1, 0);
const B: AdapterKey = (2, 0);

mod holders;
mod lease;
mod parking;
