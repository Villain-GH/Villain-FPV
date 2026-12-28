//! SimHub / Codemasters "extradata" UDP telemetry sender (`127.0.0.1:20777`).
//!
//! Emits the standard 70-float (280-byte little-endian) Codemasters DiRT / F1 packet so external
//! dashboards, RPM LEDs, bass shakers, and wind simulators (SimHub, CrewChief, DashPanel) work
//! out of the box on both Linux and Windows with zero extra dependencies.

use std::net::{Ipv4Addr, SocketAddrV4, UdpSocket};

pub const CM_FLOAT_COUNT: usize = 70;
pub const CM_PACKET_BYTES: usize = CM_FLOAT_COUNT * 4;
pub const DEFAULT_PORT: u16 = 20777;

/// Codemasters "extradata" 70-float field indices.
pub const CM_TIME: usize = 0;
pub const CM_X: usize = 4;
pub const CM_Y: usize = 5;
pub const CM_Z: usize = 6;
pub const CM_SPEED: usize = 7;
pub const CM_WVX: usize = 8;
pub const CM_WVY: usize = 9;
pub const CM_WVZ: usize = 10;
pub const CM_PITCH: usize = 11;
pub const CM_ROLL: usize = 12;
pub const CM_YAW: usize = 13;
pub const CM_SUSP_POS: usize = 17; // RL, RR, FL, FR
pub const CM_SUSP_VEL: usize = 21; // RL, RR, FL, FR
pub const CM_WHEEL_SPEED: usize = 25; // RL, RR, FL, FR
pub const CM_THROTTLE: usize = 29;
pub const CM_STEER: usize = 30;
pub const CM_BRAKE: usize = 31;
pub const CM_CLUTCH: usize = 32;
pub const CM_GEAR: usize = 33;
pub const CM_ACC_LAT: usize = 34;
pub const CM_ACC_LONG: usize = 35;
pub const CM_ENGINE_RPM: usize = 37;
pub const CM_TC: usize = 43;
pub const CM_ABS: usize = 44;
pub const CM_FUEL: usize = 45;
pub const CM_FUEL_CAP: usize = 46;
pub const CM_BRAKE_TEMP: usize = 51; // 4 corners
pub const CM_MAX_RPM: usize = 63;
pub const CM_IDLE_RPM: usize = 64;
pub const CM_MAX_GEARS: usize = 65;

/// Snapshot of live driving data formatted into a Codemasters UDP packet.
#[derive(Clone, Copy, Debug, Default)]
pub struct SimHubSnapshot {
    pub time_sec: f32,
    pub pos: [f32; 3],
    pub speed_ms: f32,
    pub world_vel: [f32; 3],
    pub pitch_deg: f32,
    pub roll_deg: f32,
    pub yaw_deg: f32,
    /// Per-wheel arrays in `[FL, FR, RL, RR]` corner order (remapped to Codemasters `RL, RR, FL, FR`).
    pub susp_pos: [f32; 4],
    pub susp_vel: [f32; 4],
    pub wheel_speed: [f32; 4],
    pub tyre_temp: [f32; 4],
    pub throttle: f32,
    pub steer: f32,
    pub brake: f32,
    pub clutch: f32,
    /// `-1` = R, `0` = N, `1..=N` = forward gear.
    pub gear: i32,
    pub lat_g: f32,
    pub long_g: f32,
    pub rpm: f32,
    pub idle_rpm: f32,
    pub max_rpm: f32,
    pub max_gears: i32,
    pub tcs_active: bool,
    pub abs_active: bool,
    /// Fuel/charge level in `0.0..=1.0`.
    pub fuel_frac: f32,
}

/// Encodes `snap` into a 280-byte little-endian Codemasters packet.
pub fn encode_codemasters(snap: &SimHubSnapshot) -> [u8; CM_PACKET_BYTES] {
    let mut f = [0.0f32; CM_FLOAT_COUNT];
    f[CM_TIME] = snap.time_sec;
    f[CM_X] = snap.pos[0];
    f[CM_Y] = snap.pos[1];
    f[CM_Z] = snap.pos[2];
    f[CM_SPEED] = snap.speed_ms;
    f[CM_WVX] = snap.world_vel[0];
    f[CM_WVY] = snap.world_vel[1];
    f[CM_WVZ] = snap.world_vel[2];
    f[CM_PITCH] = snap.pitch_deg;
    f[CM_ROLL] = snap.roll_deg;
    f[CM_YAW] = snap.yaw_deg;

    // Our corners are [FL=0, FR=1, RL=2, RR=3]; Codemasters expects [RL, RR, FL, FR].
    const CM_ORDER: [usize; 4] = [2, 3, 0, 1];
    for (cm_i, &corner) in CM_ORDER.iter().enumerate() {
        f[CM_SUSP_POS + cm_i] = snap.susp_pos[corner];
        f[CM_SUSP_VEL + cm_i] = snap.susp_vel[corner];
        f[CM_WHEEL_SPEED + cm_i] = snap.wheel_speed[corner];
        f[CM_BRAKE_TEMP + cm_i] = snap.tyre_temp[corner];
    }

    f[CM_THROTTLE] = snap.throttle.clamp(0.0, 1.0);
    f[CM_STEER] = snap.steer.clamp(-1.0, 1.0);
    f[CM_BRAKE] = snap.brake.clamp(0.0, 1.0);
    f[CM_CLUTCH] = snap.clutch.clamp(0.0, 1.0);
    f[CM_GEAR] = if snap.gear < 0 {
        10.0
    } else {
        snap.gear as f32
    };
    f[CM_ACC_LAT] = snap.lat_g;
    f[CM_ACC_LONG] = snap.long_g;

    let max_rpm = if snap.max_rpm > 500.0 {
        snap.max_rpm
    } else {
        8000.0
    };
    let idle_rpm = if snap.idle_rpm > 100.0 {
        snap.idle_rpm
    } else {
        max_rpm * 0.12
    };
    f[CM_ENGINE_RPM] = snap.rpm.max(0.0);
    f[CM_MAX_RPM] = max_rpm;
    f[CM_IDLE_RPM] = idle_rpm;
    f[CM_MAX_GEARS] = snap.max_gears.clamp(1, 10) as f32;
    f[CM_TC] = if snap.tcs_active { 1.0 } else { 0.0 };
    f[CM_ABS] = if snap.abs_active { 1.0 } else { 0.0 };
    f[CM_FUEL_CAP] = 65.0;
    f[CM_FUEL] = (snap.fuel_frac.clamp(0.0, 1.0)) * 65.0;

    let mut out = [0u8; CM_PACKET_BYTES];
    for (i, val) in f.iter().enumerate() {
        let v = if val.is_finite() { *val } else { 0.0 };
        out[i * 4..(i + 1) * 4].copy_from_slice(&v.to_le_bytes());
    }
    out
}

/// Non-blocking loopback UDP sender that opens lazily only when enabled.
#[derive(Default)]
pub struct SimHubSender {
    sock: Option<UdpSocket>,
    port: u16,
}

impl SimHubSender {
    pub fn close(&mut self) {
        self.sock = None;
    }

    pub fn send(&mut self, enabled: bool, port: u16, snap: &SimHubSnapshot) {
        if !enabled {
            self.sock = None;
            return;
        }
        let port = if port == 0 { DEFAULT_PORT } else { port };
        if self.sock.is_none() || self.port != port {
            self.port = port;
            if let Ok(s) = UdpSocket::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0)) {
                let _ = s.set_nonblocking(true);
                self.sock = Some(s);
            }
        }
        if let Some(sock) = self.sock.as_ref() {
            let pkt = encode_codemasters(snap);
            let dst = SocketAddrV4::new(Ipv4Addr::LOCALHOST, self.port);
            let _ = sock.send_to(&pkt, dst);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read_f32(pkt: &[u8; CM_PACKET_BYTES], idx: usize) -> f32 {
        f32::from_le_bytes(pkt[idx * 4..(idx + 1) * 4].try_into().unwrap())
    }

    #[test]
    fn encodes_codemasters_layout_and_corner_remap() {
        let snap = SimHubSnapshot {
            time_sec: 12.5,
            speed_ms: 30.0,
            susp_pos: [0.1, 0.2, 0.3, 0.4], // FL, FR, RL, RR
            throttle: 0.8,
            steer: -0.25,
            brake: 0.1,
            gear: -1, // Reverse -> 10.0
            rpm: 4500.0,
            max_rpm: 7200.0,
            max_gears: 6,
            abs_active: true,
            fuel_frac: 0.5,
            ..Default::default()
        };
        let pkt = encode_codemasters(&snap);
        assert_eq!(pkt.len(), 280);
        assert!((read_f32(&pkt, CM_TIME) - 12.5).abs() < 1e-5);
        assert!((read_f32(&pkt, CM_SPEED) - 30.0).abs() < 1e-5);
        // Codemasters order: RL, RR, FL, FR -> 0.3, 0.4, 0.1, 0.2
        assert!((read_f32(&pkt, CM_SUSP_POS) - 0.3).abs() < 1e-5);
        assert!((read_f32(&pkt, CM_SUSP_POS + 1) - 0.4).abs() < 1e-5);
        assert!((read_f32(&pkt, CM_SUSP_POS + 2) - 0.1).abs() < 1e-5);
        assert!((read_f32(&pkt, CM_SUSP_POS + 3) - 0.2).abs() < 1e-5);
        assert!((read_f32(&pkt, CM_GEAR) - 10.0).abs() < 1e-5);
        assert!((read_f32(&pkt, CM_ENGINE_RPM) - 4500.0).abs() < 1e-5);
        assert!((read_f32(&pkt, CM_ABS) - 1.0).abs() < 1e-5);
        assert!((read_f32(&pkt, CM_FUEL) - 32.5).abs() < 1e-4);
    }
}
