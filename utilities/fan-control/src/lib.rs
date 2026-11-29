mod smc;
use smc::{Key, Smc};

type Result<T> = std::result::Result<T, String>;

fn byte(key: &Key) -> Result<u8> {
    match (&key.kind, key.bytes.as_slice()) {
        (b"ui8 ", [v]) => Ok(*v),
        _ => Err("Unexpected SMC byte format".into()),
    }
}

fn rpm(key: &Key) -> Result<f32> {
    let value = match (&key.kind, key.bytes.as_slice()) {
        (b"flt ", [a, b, c, d]) => f32::from_le_bytes([*a, *b, *c, *d]),
        (b"fpe2", [a, b]) => f32::from(u16::from_be_bytes([*a, *b])) / 4.0,
        _ => return Err("Unsupported RPM encoding".into()),
    };
    if value.is_finite() && (0.0..=32000.0).contains(&value) {
        Ok(value)
    } else {
        Err("Invalid fan RPM".into())
    }
}

trait Transport {
    fn read(&self, key: &str) -> Result<Key>;
    fn write(&self, key: &str, value: &[u8]) -> Result<()>;
}
impl Transport for Smc {
    fn read(&self, key: &str) -> Result<Key> {
        Smc::read(self, key)
    }
    fn write(&self, key: &str, value: &[u8]) -> Result<()> {
        Smc::write(self, key, value)
    }
}

struct Fan {
    mode: String,
    target: String,
    low: Key,
    high: Key,
    owned: bool,
}

pub struct FanStatus {
    number: usize,
    actual: f32,
    target: f32,
    low: f32,
    high: f32,
    mode: u8,
}
impl FanStatus {
    pub fn automatic(&self) -> bool {
        matches!(self.mode, 0 | 3)
    }
}
impl std::fmt::Display for FanStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Fan {}: {:.0} RPM · target {:.0} · range {:.0}–{:.0} · mode {}",
            self.number, self.actual, self.target, self.low, self.high, self.mode
        )
    }
}
pub struct Fans {
    smc: Box<dyn Transport>,
    fans: Vec<Fan>,
}

impl Fans {
    pub fn discover() -> Result<Self> {
        Self::from_transport(Box::new(Smc::open()?))
    }

    fn from_transport(smc: Box<dyn Transport>) -> Result<Self> {
        let count = byte(&smc.read("FNum")?)?;
        if count == 0 {
            return Err("No fans detected".into());
        }
        if count > 10 {
            return Err(format!("Unsupported fan count {count}"));
        }
        let mut fans = Vec::new();
        for i in 0..count {
            let mode = [format!("F{i}Md"), format!("F{i}md")]
                .into_iter()
                .find(|k| smc.read(k).and_then(|v| byte(&v)).is_ok())
                .ok_or_else(|| format!("Fan {i} has no supported per-fan mode key"))?;
            let target = format!("F{i}Tg");
            let cur = smc.read(&target)?;
            let low = smc.read(&format!("F{i}Mn"))?;
            let high = smc.read(&format!("F{i}Mx"))?;
            if rpm(&low)? >= rpm(&high)? || cur.kind != low.kind || cur.kind != high.kind {
                return Err(format!("Fan {i} has incompatible RPM limits"));
            }
            rpm(&cur)?;
            fans.push(Fan {
                mode,
                target,
                low,
                high,
                owned: false,
            });
        }
        Ok(Self { smc, fans })
    }

    pub fn status(&self) -> Result<Vec<FanStatus>> {
        self.fans
            .iter()
            .enumerate()
            .map(|(i, f)| {
                Ok(FanStatus {
                    number: i + 1,
                    actual: rpm(&self.smc.read(&format!("F{i}Ac"))?)?,
                    target: rpm(&self.smc.read(&f.target)?)?,
                    low: rpm(&f.low)?,
                    high: rpm(&f.high)?,
                    mode: byte(&self.smc.read(&f.mode)?)?,
                })
            })
            .collect()
    }

    pub fn restore(&mut self) -> Result<()> {
        let mut errors = Vec::new();
        for f in &mut self.fans {
            if f.owned {
                let restored = self.smc.write(&f.mode, &[0]).and_then(|()| {
                    match byte(&self.smc.read(&f.mode)?)? {
                        0 | 3 => Ok(()),
                        _ => Err(format!("{} still in manual mode", f.mode)),
                    }
                });
                match restored {
                    Ok(()) => f.owned = false,
                    Err(e) => errors.push(e),
                }
            }
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors.join(", "))
        }
    }

    /// Explicit recovery after an interrupted helper. Caller must hold the session lock.
    pub fn recover_automatic(&mut self) -> Result<()> {
        for f in &mut self.fans {
            f.owned = byte(&self.smc.read(&f.mode)?)? == 1;
        }
        self.restore()
    }

    fn require_quiet_fans(&self) -> Result<()> {
        for (i, f) in self.fans.iter().enumerate() {
            let low = rpm(&f.low)?;
            let ceiling = low + 0.15 * (rpm(&f.high)? - low);
            if rpm(&self.smc.read(&format!("F{i}Ac"))?)? > ceiling
                || rpm(&self.smc.read(&f.target)?)? > ceiling
            {
                return Err(
                    "Cooling demand is elevated. Try Silent after the Mac cools down".into(),
                );
            }
        }
        Ok(())
    }

    pub fn apply(&mut self, turbo: bool) -> Result<()> {
        self.restore()?;
        if !turbo {
            self.require_quiet_fans()?;
        }
        for f in &self.fans {
            if !matches!(byte(&self.smc.read(&f.mode)?)?, 0 | 3) {
                return Err(format!("{} is already under external control", f.mode));
            }
        }
        let result = self.fans.iter_mut().try_for_each(|f| {
            self.smc.write(&f.mode, &[1])?;
            f.owned = true;
            let target = if turbo { &f.high } else { &f.low };
            self.smc.write(&f.target, &target.bytes)?;
            for attempt in 0..5 {
                if byte(&self.smc.read(&f.mode)?)? == 1
                    && (rpm(&self.smc.read(&f.target)?)? - rpm(target)?).abs() <= 1.0
                {
                    return Ok(());
                }
                if attempt < 4 {
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
            }
            Err(format!("Firmware did not confirm {}", f.target))
        });
        if let Err(e) = result {
            self.restore()
                .map_err(|r| format!("{e}. Restore failed: {r}"))?;
            return Err(e);
        }
        Ok(())
    }
}

impl Drop for Fans {
    fn drop(&mut self) {
        if let Err(e) = self.restore() {
            eprintln!("Fan restore failed: {e}")
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn check_firmware_values() {
        let key = |kind, bytes| Key { kind, bytes };
        assert_eq!(rpm(&key(*b"fpe2", vec![0x1f, 0x40])), Ok(2000.0));
        assert_eq!(
            rpm(&key(*b"flt ", 6200f32.to_le_bytes().to_vec())),
            Ok(6200.0)
        );
        assert!(rpm(&key(*b"flt ", f32::NAN.to_le_bytes().to_vec())).is_err());
        assert!(byte(&key(*b"ui8 ", vec![])).is_err());
    }

    use std::{cell::RefCell, collections::HashMap, rc::Rc};
    struct Fake {
        modes: Rc<RefCell<Vec<u8>>>,
        targets: RefCell<HashMap<String, Vec<u8>>>,
        reject: Option<&'static str>,
    }
    impl Transport for Fake {
        fn read(&self, key: &str) -> Result<Key> {
            let octet = |v| Key {
                kind: *b"ui8 ",
                bytes: vec![v],
            };
            if key == "FNum" {
                return Ok(octet(self.modes.borrow().len() as u8));
            }
            let index = usize::from(key.as_bytes()[1] - b'0');
            let n = match &key[2..] {
                "Md" => return Ok(octet(self.modes.borrow()[index])),
                "Tg" => {
                    return Ok(Key {
                        kind: *b"flt ",
                        bytes: self
                            .targets
                            .borrow()
                            .get(key)
                            .cloned()
                            .unwrap_or_else(|| 1200f32.to_le_bytes().to_vec()),
                    });
                }
                "Mn" | "Ac" => 1200f32,
                "Mx" => 7000f32,
                _ => return Err(key.into()),
            };
            Ok(Key {
                kind: *b"flt ",
                bytes: n.to_le_bytes().to_vec(),
            })
        }
        fn write(&self, key: &str, b: &[u8]) -> Result<()> {
            if self.reject == Some(key) {
                return Err("rejected".into());
            }
            if key.ends_with("Md") {
                self.modes.borrow_mut()[usize::from(key.as_bytes()[1] - b'0')] = b[0]
            } else {
                self.targets.borrow_mut().insert(key.into(), b.to_vec());
            }
            Ok(())
        }
    }
    fn setup(modes: Vec<u8>, reject: Option<&'static str>) -> (Fans, Rc<RefCell<Vec<u8>>>) {
        let modes = Rc::new(RefCell::new(modes));
        (
            Fans::from_transport(Box::new(Fake {
                modes: modes.clone(),
                targets: Default::default(),
                reject,
            }))
            .unwrap(),
            modes,
        )
    }
    #[test]
    fn second_fan_failure_returns_both_to_auto() {
        let (mut fans, modes) = setup(vec![0, 0], Some("F1Tg"));
        assert!(fans.apply(true).is_err());
        assert_eq!(*modes.borrow(), vec![0, 0]);
    }
    #[test]
    fn respects_another_controller() {
        let (mut fans, modes) = setup(vec![0, 1], None);
        assert!(fans.apply(true).is_err());
        drop(fans);
        assert_eq!(*modes.borrow(), vec![0, 1]);
    }
    #[test]
    fn silent_refuses_high_cooling_demand() {
        let (mut fans, modes) = setup(vec![0], None);
        fans.smc.write("F0Tg", &5000f32.to_le_bytes()).unwrap();
        assert!(fans.apply(false).is_err());
        assert_eq!(*modes.borrow(), vec![0]);
    }

    #[test]
    fn presets_release_on_disconnect() {
        for turbo in [false, true] {
            let (mut fans, modes) = setup(vec![0, 3], None);
            fans.apply(turbo).unwrap();
            assert_eq!(*modes.borrow(), vec![1, 1]);
            for i in 0..2 {
                assert_eq!(
                    rpm(&fans.smc.read(&format!("F{i}Tg")).unwrap()).unwrap(),
                    if turbo { 7000.0 } else { 1200.0 }
                );
            }
            drop(fans);
            assert_eq!(*modes.borrow(), vec![0, 0]);
        }
    }
}
