//! Modbus TCP, read side only: what Downrange needs to poll a DAQ such as a LabJack T-series,
//! or a PLC, a power meter or a flow computer, for values.
//!
//! Only function 3 (read holding registers) and function 4 (read input registers) are ever sent.
//! Downrange writes nothing to the device. That's deliberate: it watches.
//!
//! A register is named one of these ways:
//!
//! - `AIN<n>`: a LabJack analog input. FLOAT32 at address 2n, the way LabJack's Modbus map lays
//!   them out (support.labjack.com, "Modbus Map", T-series datasheet section 3.1).
//! - `<address>:<type>` or `hr<address>:<type>`: holding registers, function 3.
//! - `ir<address>:<type>`: input registers, function 4.
//!
//! Types: u16, i16, u32, i32, f32. 32-bit values take two registers, most significant word first,
//! as the Modbus spec and LabJack do. Some devices put the low word first; `swapped` reads those.
//! Addresses are the 0-based ones on the wire, not the 40001-style numbers some manuals print.

use std::io::{Read, Write};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ty {
    U16,
    I16,
    U32,
    I32,
    F32,
}

impl Ty {
    pub fn words(self) -> u16 {
        match self {
            Ty::U16 | Ty::I16 => 1,
            _ => 2,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reg {
    /// 3 or 4.
    pub function: u8,
    pub address: u16,
    pub ty: Ty,
}

pub fn parse_reg(spec: &str) -> Result<Reg, String> {
    let s = spec.trim();
    let bad =
        || format!("register '{s}': use AIN<n>, <address>:<type>, hr<address>:<type> or ir<address>:<type>, with type u16, i16, u32, i32 or f32");
    if let Some(n) = s.strip_prefix("AIN").or_else(|| s.strip_prefix("ain")) {
        let n: u16 = n.parse().map_err(|_| bad())?;
        if n > 254 {
            return Err(format!("{s}: LabJack's map goes up to AIN254"));
        }
        return Ok(Reg {
            function: 4,
            address: n * 2,
            ty: Ty::F32,
        });
    }
    let (addr, ty) = s.split_once(':').ok_or_else(bad)?;
    let (function, addr) = if let Some(a) = addr.strip_prefix("ir") {
        (4, a)
    } else if let Some(a) = addr.strip_prefix("hr") {
        (3, a)
    } else {
        (3, addr)
    };
    let address: u16 = addr.parse().map_err(|_| bad())?;
    let ty = match ty {
        "u16" => Ty::U16,
        "i16" => Ty::I16,
        "u32" => Ty::U32,
        "i32" => Ty::I32,
        "f32" => Ty::F32,
        _ => return Err(bad()),
    };
    if address as u32 + ty.words() as u32 > 65_536 {
        return Err(format!("{s}: runs past address 65535"));
    }
    Ok(Reg { function, address, ty })
}

/// A Modbus TCP request: MBAP header (transaction, protocol 0, length 6, unit) and the PDU.
pub fn request(transaction: u16, unit: u8, function: u8, address: u16, count: u16) -> [u8; 12] {
    let mut b = [0u8; 12];
    b[0..2].copy_from_slice(&transaction.to_be_bytes());
    b[4..6].copy_from_slice(&6u16.to_be_bytes());
    b[6] = unit;
    b[7] = function;
    b[8..10].copy_from_slice(&address.to_be_bytes());
    b[10..12].copy_from_slice(&count.to_be_bytes());
    b
}

#[derive(Debug, Clone, PartialEq)]
pub enum Reply {
    Registers(Vec<u16>),
    /// The device answered with an exception code.
    Exception(u8),
}

/// The standard exception codes, in words.
pub fn exception_text(code: u8) -> &'static str {
    match code {
        1 => "illegal function",
        2 => "illegal data address",
        3 => "illegal data value",
        4 => "server device failure",
        5 => "acknowledge",
        6 => "server device busy",
        10 => "gateway path unavailable",
        11 => "gateway target device failed to respond",
        _ => "unknown exception",
    }
}

/// One reply from the front of `buf`. `Ok(None)`: not all of it has arrived yet. On success the
/// number of bytes used comes back too.
pub fn parse_reply(buf: &[u8], transaction: u16, function: u8) -> Result<Option<(Reply, usize)>, String> {
    if buf.len() < 7 {
        return Ok(None);
    }
    let len = u16::from_be_bytes([buf[4], buf[5]]) as usize;
    if !(2..=254).contains(&len) {
        return Err(format!("a reply that says it is {len} bytes long"));
    }
    if buf.len() < 6 + len {
        return Ok(None);
    }
    let frame = &buf[..6 + len];
    let tid = u16::from_be_bytes([frame[0], frame[1]]);
    if tid != transaction {
        return Err(format!("a reply to request {tid} while waiting for {transaction}"));
    }
    if frame[2] != 0 || frame[3] != 0 {
        return Err("a reply that isn't Modbus (protocol id not 0)".into());
    }
    let f = frame[7];
    if f == function | 0x80 {
        return Ok(Some((Reply::Exception(*frame.get(8).ok_or("a short exception reply")?), frame.len())));
    }
    if f != function {
        return Err(format!("a reply for function {f} to a function {function} request"));
    }
    let n = *frame.get(8).ok_or("a short reply")? as usize;
    if !n.is_multiple_of(2) || frame.len() != 9 + n {
        return Err(format!("a reply with {n} data bytes in a {}-byte frame", frame.len()));
    }
    let words = frame[9..].chunks(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
    Ok(Some((Reply::Registers(words), frame.len())))
}

/// A register's value from its words.
pub fn value(words: &[u16], ty: Ty, swapped: bool) -> f64 {
    let w32 = || {
        let (hi, lo) = if swapped { (words[1], words[0]) } else { (words[0], words[1]) };
        ((hi as u32) << 16) | lo as u32
    };
    match ty {
        Ty::U16 => words[0] as f64,
        Ty::I16 => words[0] as i16 as f64,
        Ty::U32 => w32() as f64,
        Ty::I32 => w32() as i32 as f64,
        Ty::F32 => f32::from_bits(w32()) as f64,
    }
}

/// One request that covers several registers next to each other.
#[derive(Debug, Clone, PartialEq)]
pub struct Span {
    pub function: u8,
    pub start: u16,
    pub count: u16,
    /// (index into the register list, word offset in this read).
    pub members: Vec<(usize, u16)>,
}

/// The fewest requests that cover `regs`: same function, gaps of up to 8 unused registers
/// bridged, at most 125 registers each (the Modbus limit for function 3 and 4).
pub fn plan(regs: &[Reg]) -> Vec<Span> {
    let mut order: Vec<usize> = (0..regs.len()).collect();
    order.sort_by_key(|&i| (regs[i].function, regs[i].address));
    let mut out: Vec<Span> = Vec::new();
    for i in order {
        let r = regs[i];
        let end = r.address as u32 + r.ty.words() as u32;
        if let Some(last) = out.last_mut() {
            let last_end = last.start as u32 + last.count as u32;
            if last.function == r.function && (r.address as u32) <= last_end + 8 && end - last.start as u32 <= 125 {
                last.count = (end.max(last_end) - last.start as u32) as u16;
                last.members.push((i, r.address - last.start));
                continue;
            }
        }
        out.push(Span {
            function: r.function,
            start: r.address,
            count: r.ty.words(),
            members: vec![(i, 0)],
        });
    }
    out
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct PollStats {
    pub polls: u64,
    pub requests: u64,
    pub exceptions: u64,
    /// The last exception, in words, with the request it answered.
    pub last_exception: String,
}

/// Polls one device over a byte stream (a TcpStream, or anything for tests).
pub struct Poller {
    pub regs: Vec<Reg>,
    reads: Vec<Span>,
    pub unit: u8,
    pub swapped: bool,
    transaction: u16,
    pub stats: PollStats,
}

impl Poller {
    pub fn new(regs: Vec<Reg>, unit: u8, swapped: bool) -> Poller {
        let reads = plan(&regs);
        Poller {
            regs,
            reads,
            unit,
            swapped,
            transaction: 0,
            stats: PollStats::default(),
        }
    }

    pub fn requests_per_poll(&self) -> usize {
        self.reads.len()
    }

    /// Read every register once. `None` for a register the device answered with an exception.
    /// An I/O error or a reply that doesn't fit is an error: the caller reconnects.
    pub fn poll<S: Read + Write>(&mut self, s: &mut S) -> Result<Vec<Option<f64>>, String> {
        self.stats.polls += 1;
        let mut out = vec![None; self.regs.len()];
        for rd in &self.reads {
            self.transaction = self.transaction.wrapping_add(1);
            self.stats.requests += 1;
            s.write_all(&request(self.transaction, self.unit, rd.function, rd.start, rd.count))
                .map_err(|e| format!("sending: {e}"))?;
            let mut buf = Vec::with_capacity(9 + 2 * rd.count as usize);
            let reply = loop {
                if let Some((r, _)) = parse_reply(&buf, self.transaction, rd.function)? {
                    break r;
                }
                let mut chunk = [0u8; 512];
                let n = s.read(&mut chunk).map_err(|e| format!("waiting for the reply: {e}"))?;
                if n == 0 {
                    return Err("the device closed the connection".into());
                }
                buf.extend_from_slice(&chunk[..n]);
            };
            match reply {
                Reply::Exception(code) => {
                    self.stats.exceptions += 1;
                    self.stats.last_exception = format!(
                        "{} (code {code}) reading {} registers from address {} with function {}",
                        exception_text(code),
                        rd.count,
                        rd.start,
                        rd.function
                    );
                }
                Reply::Registers(words) => {
                    if words.len() != rd.count as usize {
                        return Err(format!("asked for {} registers, got {}", rd.count, words.len()));
                    }
                    for &(i, off) in &rd.members {
                        let r = self.regs[i];
                        let w = &words[off as usize..(off + r.ty.words()) as usize];
                        out[i] = Some(value(w, r.ty, self.swapped));
                    }
                }
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A command and reply posted on LabJack's forum ("AIN0 read through Modbus TCP protocol"):
    /// function 4, address 0, 2 registers, and the T7's answer.
    #[test]
    fn the_labjack_forum_exchange_matches() {
        let ain0 = parse_reg("AIN0").unwrap();
        let req = request(0, 0, ain0.function, ain0.address, ain0.ty.words());
        let hex: String = req.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(hex, "000000000006000400000002");
        let reply = [0u8, 0, 0, 0, 0, 7, 0, 4, 4, 64, 82, 72, 16];
        let (r, used) = parse_reply(&reply, 0, 4).unwrap().unwrap();
        assert_eq!(used, 13);
        let Reply::Registers(w) = r else { panic!() };
        let v = value(&w, Ty::F32, false);
        assert!(
            (v - f32::from_be_bytes([64, 82, 72, 16]) as f64).abs() < 1e-12 && (v - 3.2857).abs() < 1e-3,
            "{v}"
        );
        // The same post's 0 V reading.
        let w = [u16::from_be_bytes([186, 243]), u16::from_be_bytes([160, 0])];
        assert!(value(&w, Ty::F32, false).abs() < 0.002);
    }

    #[test]
    fn register_names_and_types() {
        assert_eq!(
            parse_reg("AIN3").unwrap(),
            Reg {
                function: 4,
                address: 6,
                ty: Ty::F32
            }
        );
        assert_eq!(
            parse_reg("100:u16").unwrap(),
            Reg {
                function: 3,
                address: 100,
                ty: Ty::U16
            }
        );
        assert_eq!(
            parse_reg("ir7:i32").unwrap(),
            Reg {
                function: 4,
                address: 7,
                ty: Ty::I32
            }
        );
        assert!(parse_reg("65535:f32").is_err() && parse_reg("AIN300").is_err() && parse_reg("12").is_err());
        assert_eq!(value(&[0xffff], Ty::I16, false), -1.0);
        assert_eq!(value(&[0x0001, 0x0000], Ty::U32, false), 65536.0);
        assert_eq!(value(&[0x0000, 0x0001], Ty::U32, true), 65536.0);
    }

    #[test]
    fn neighbours_share_a_request() {
        let regs: Vec<Reg> = ["AIN0", "AIN1", "AIN3", "AIN100", "10:u16", "11:u16"]
            .iter()
            .map(|s| parse_reg(s).unwrap())
            .collect();
        let p = plan(&regs);
        assert_eq!(p.len(), 3, "{p:?}");
        assert_eq!((p[0].function, p[0].start, p[0].count), (3, 10, 2));
        assert_eq!((p[1].function, p[1].start, p[1].count), (4, 0, 8));
        assert_eq!((p[2].start, p[2].count), (200, 2));
    }

    /// A pretend device: answers reads of a register bank, and an exception past its end.
    struct Fake {
        bank: Vec<u16>,
        inbox: Vec<u8>,
        outbox: std::collections::VecDeque<u8>,
    }
    impl Write for Fake {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.inbox.extend_from_slice(b);
            while self.inbox.len() >= 12 {
                let q: Vec<u8> = self.inbox.drain(..12).collect();
                let (start, count) = (u16::from_be_bytes([q[8], q[9]]) as usize, u16::from_be_bytes([q[10], q[11]]) as usize);
                let mut r = q[0..4].to_vec();
                if start + count > self.bank.len() {
                    r.extend_from_slice(&[0, 3, q[6], q[7] | 0x80, 2]);
                } else {
                    r.extend_from_slice(&((3 + 2 * count) as u16).to_be_bytes());
                    r.extend_from_slice(&[q[6], q[7], (2 * count) as u8]);
                    for w in &self.bank[start..start + count] {
                        r.extend_from_slice(&w.to_be_bytes());
                    }
                }
                // Trickle it out a few bytes at a time, as TCP may.
                self.outbox.extend(r);
            }
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    impl Read for Fake {
        fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
            let n = self.outbox.len().min(b.len()).min(5);
            for x in b.iter_mut().take(n) {
                *x = self.outbox.pop_front().unwrap();
            }
            Ok(n)
        }
    }

    #[test]
    fn a_poll_reads_every_register_and_reports_exceptions() {
        let mut bank = vec![0u16; 20];
        let pc = 412.5f32.to_bits();
        bank[0] = (pc >> 16) as u16;
        bank[1] = pc as u16;
        bank[10] = 0xfff6; // -10 as i16
        let mut dev = Fake {
            bank,
            inbox: Vec::new(),
            outbox: Default::default(),
        };
        let regs = ["AIN0", "ir10:i16", "hr500:u16"].iter().map(|s| parse_reg(s).unwrap()).collect();
        let mut p = Poller::new(regs, 1, false);
        let v = p.poll(&mut dev).unwrap();
        assert_eq!(v, vec![Some(412.5), Some(-10.0), None]);
        assert_eq!((p.stats.requests, p.stats.exceptions), (2, 1));
        assert!(
            p.stats.last_exception.starts_with("illegal data address (code 2)"),
            "{}",
            p.stats.last_exception
        );
        assert_eq!(p.poll(&mut dev).unwrap()[0], Some(412.5));
    }

    #[test]
    fn replies_that_dont_fit_are_errors() {
        let ok = [0u8, 1, 0, 0, 0, 5, 1, 3, 2, 0, 7];
        assert!(parse_reply(&ok[..6], 1, 3).unwrap().is_none());
        assert!(parse_reply(&ok, 2, 3).is_err());
        assert!(parse_reply(&ok, 1, 4).is_err());
        let mut bad = ok;
        bad[2] = 1;
        assert!(parse_reply(&bad, 1, 3).is_err());
    }
}
