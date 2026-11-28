pub mod cmp;
pub mod color_set;
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "Consumed by M2-B/M3 character assembly")
)]
pub mod eqdp;
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "Consumed by M2-B/M3 character assembly")
)]
pub mod eqp;
pub mod est;
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "Consumed by M2-B/M3 character assembly")
)]
pub mod excel;
pub mod imc;
pub mod paths;
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "Consumed by M2-B/M3 character assembly")
)]
pub mod pbd;
pub mod stm;
