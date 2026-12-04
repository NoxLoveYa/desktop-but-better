//! DWM's window animations: the measurement of their curves (`measure`, `report`) and the
//! acceptance of the animations the mirror plays (`window`, `compare`).

pub mod compare;
pub mod measure;
pub mod report;
pub mod window;