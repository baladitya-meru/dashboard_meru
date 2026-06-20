//! Binary tick packet parser (Kite WS format).
//!
//! Wire format:
//!   [u16 num_packets] then for each packet: [u16 length][payload]
//! Payload length selects the mode:
//!   8        -> LTP
//!   28 / 32  -> Index (quote / quote+timestamp)
//!   44       -> Quote
//!   >= 184   -> Full (with 5-level market depth)
//!
//! Prices are integers scaled by a per-segment divisor (100 for most, 10^7 for
//! NSE/BSE currency derivatives, 10^4 for BSE currency). The segment is the low
//! byte of the instrument token.

use anyhow::{anyhow, bail, Result};
use chrono::{DateTime, Utc};
use kite_types::{DepthLevel, MarketDepth, Ohlc, Tick, TickMode};

// Exchange segment codes (low byte of instrument_token).
const SEG_CDS: i64 = 3; // NSE currency derivatives
const SEG_BCD: i64 = 6; // BSE currency derivatives
const SEG_INDICES: i64 = 9;

fn segment(token: u64) -> i64 {
    (token as i64) & 0xff
}

fn divisor_for(token: u64) -> f64 {
    match segment(token) {
        SEG_CDS => 10_000_000.0,
        SEG_BCD => 10_000.0,
        _ => 100.0,
    }
}

fn is_index(token: u64) -> bool {
    segment(token) == SEG_INDICES
}

fn read_i32(b: &[u8], o: usize) -> Result<i32> {
    let s = b
        .get(o..o + 4)
        .ok_or_else(|| anyhow!("short packet: need 4 bytes at offset {o}, len {}", b.len()))?;
    Ok(i32::from_be_bytes([s[0], s[1], s[2], s[3]]))
}

fn read_u32(b: &[u8], o: usize) -> Result<u32> {
    Ok(read_i32(b, o)? as u32)
}

fn read_i16(b: &[u8], o: usize) -> Result<i16> {
    let s = b
        .get(o..o + 2)
        .ok_or_else(|| anyhow!("short packet: need 2 bytes at offset {o}, len {}", b.len()))?;
    Ok(i16::from_be_bytes([s[0], s[1]]))
}

/// Split a binary frame into individual ticks.
///
/// Heartbeats (frames shorter than 2 bytes, or declaring 0 packets) parse to an
/// empty `Vec` rather than an error.
pub fn parse_packet(bytes: &[u8]) -> Result<Vec<Tick>> {
    if bytes.len() < 2 {
        return Ok(Vec::new()); // heartbeat / empty frame
    }
    let num_packets = u16::from_be_bytes([bytes[0], bytes[1]]) as usize;
    let mut ticks = Vec::with_capacity(num_packets);
    let mut pos = 2usize;

    for i in 0..num_packets {
        let len = u16::from_be_bytes(
            bytes
                .get(pos..pos + 2)
                .ok_or_else(|| anyhow!("truncated length header for packet {i}"))?
                .try_into()
                .unwrap(),
        ) as usize;
        pos += 2;
        let payload = bytes
            .get(pos..pos + len)
            .ok_or_else(|| anyhow!("truncated payload for packet {i} (need {len} bytes)"))?;
        pos += len;
        ticks.push(parse_tick(payload)?);
    }
    Ok(ticks)
}

fn ts_from_epoch(secs: i32) -> DateTime<Utc> {
    DateTime::<Utc>::from_timestamp(secs as i64, 0).unwrap_or_else(Utc::now)
}

fn change_pct(ltp: f64, close: f64) -> Option<f64> {
    (close.abs() > f64::EPSILON).then(|| (ltp - close) / close * 100.0)
}

fn parse_tick(p: &[u8]) -> Result<Tick> {
    let token = read_u32(p, 0)? as u64;
    let div = divisor_for(token);
    let price = |o: usize| -> Result<f64> { Ok(read_i32(p, o)? as f64 / div) };

    let mut tick = Tick {
        instrument_token: token,
        mode: TickMode::Ltp,
        timestamp: Utc::now(),
        ltp: 0.0,
        last_qty: None,
        avg_price: None,
        volume: None,
        buy_qty: None,
        sell_qty: None,
        ohlc: None,
        change_pct: None,
        oi: None,
        oi_day_high: None,
        oi_day_low: None,
        depth: None,
    };

    match p.len() {
        // ---- LTP mode ----
        8 => {
            tick.mode = TickMode::Ltp;
            tick.ltp = price(4)?;
        }

        // ---- Index (quote / quote+timestamp) ----
        // Note: index OHLC order is high, low, open, close.
        28 | 32 => {
            tick.mode = TickMode::Quote;
            tick.ltp = price(4)?;
            let ohlc = Ohlc {
                high: price(8)?,
                low: price(12)?,
                open: price(16)?,
                close: price(20)?,
            };
            tick.change_pct = change_pct(tick.ltp, ohlc.close);
            tick.ohlc = Some(ohlc);
            if p.len() == 32 {
                tick.timestamp = ts_from_epoch(read_i32(p, 28)?);
            }
            debug_assert!(is_index(token), "index-sized packet for non-index token");
        }

        // ---- Quote mode (tradable) ----
        44 => {
            tick.mode = TickMode::Quote;
            tick.ltp = price(4)?;
            tick.last_qty = Some(read_u32(p, 8)?);
            tick.avg_price = Some(price(12)?);
            tick.volume = Some(read_u32(p, 16)? as u64);
            tick.buy_qty = Some(read_u32(p, 20)? as u64);
            tick.sell_qty = Some(read_u32(p, 24)? as u64);
            let ohlc = Ohlc {
                open: price(28)?,
                high: price(32)?,
                low: price(36)?,
                close: price(40)?,
            };
            tick.change_pct = change_pct(tick.ltp, ohlc.close);
            tick.ohlc = Some(ohlc);
        }

        // ---- Full mode (tradable, with 5-level depth) ----
        len if len >= 184 => {
            tick.mode = TickMode::Full;
            tick.ltp = price(4)?;
            tick.last_qty = Some(read_u32(p, 8)?);
            tick.avg_price = Some(price(12)?);
            tick.volume = Some(read_u32(p, 16)? as u64);
            tick.buy_qty = Some(read_u32(p, 20)? as u64);
            tick.sell_qty = Some(read_u32(p, 24)? as u64);
            let ohlc = Ohlc {
                open: price(28)?,
                high: price(32)?,
                low: price(36)?,
                close: price(40)?,
            };
            tick.change_pct = change_pct(tick.ltp, ohlc.close);
            tick.ohlc = Some(ohlc);
            // 44: last trade time, 48: oi, 52: oi day high, 56: oi day low, 60: exchange ts
            tick.oi = Some(read_u32(p, 48)? as u64);
            tick.oi_day_high = Some(read_u32(p, 52)? as u64);
            tick.oi_day_low = Some(read_u32(p, 56)? as u64);
            tick.timestamp = ts_from_epoch(read_i32(p, 60)?);
            tick.depth = Some(parse_depth(p, div)?);
        }

        other => bail!("unknown tick packet length: {other} bytes"),
    }

    Ok(tick)
}

/// Parse the 5-level depth block starting at offset 64.
/// Layout: 10 entries × 12 bytes = [u32 qty][i32 price][i16 orders][2 pad];
/// first 5 are bids, next 5 are asks.
fn parse_depth(p: &[u8], div: f64) -> Result<MarketDepth> {
    const DEPTH_START: usize = 64;
    const ENTRY: usize = 12;

    let read_level = |idx: usize| -> Result<DepthLevel> {
        let o = DEPTH_START + idx * ENTRY;
        Ok(DepthLevel {
            quantity: read_u32(p, o)?,
            price: read_i32(p, o + 4)? as f64 / div,
            orders: read_i16(p, o + 8)? as u16,
        })
    };

    let mut bids = [DepthLevel::default(); 5];
    let mut asks = [DepthLevel::default(); 5];
    for i in 0..5 {
        bids[i] = read_level(i)?;
        asks[i] = read_level(5 + i)?;
    }
    Ok(MarketDepth { bids, asks })
}

#[cfg(test)]
mod tests {
    use super::*;

    // NSE equity token (segment 1 -> divisor 100). e.g. INFY.
    const NSE_TOKEN: u64 = 408065;
    // NIFTY 50 index token (segment 9 -> index packets).
    const NIFTY_TOKEN: u64 = 256265;

    fn be(v: i32) -> [u8; 4] {
        v.to_be_bytes()
    }

    /// Frame one or more payloads with the [count][len][payload]... header.
    fn frame(payloads: &[&[u8]]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&(payloads.len() as u16).to_be_bytes());
        for p in payloads {
            out.extend_from_slice(&(p.len() as u16).to_be_bytes());
            out.extend_from_slice(p);
        }
        out
    }

    #[test]
    fn segment_and_divisor_classification() {
        assert_eq!(segment(NSE_TOKEN), 1);
        assert_eq!(segment(NIFTY_TOKEN), 9);
        assert!(is_index(NIFTY_TOKEN));
        assert!(!is_index(NSE_TOKEN));
        assert_eq!(divisor_for(NSE_TOKEN), 100.0);
        // NSE currency (segment 3) uses 10^7.
        assert_eq!(divisor_for(3), 10_000_000.0);
    }

    #[test]
    fn empty_frame_is_heartbeat() {
        assert!(parse_packet(&[]).unwrap().is_empty());
        assert!(parse_packet(&[0x00]).unwrap().is_empty());
        assert!(parse_packet(&0u16.to_be_bytes()).unwrap().is_empty());
    }

    #[test]
    fn parses_ltp_packet() {
        let mut payload = Vec::new();
        payload.extend_from_slice(&be(NSE_TOKEN as i32)); // token
        payload.extend_from_slice(&be(150_000)); // ltp = 1500.00
        let frame = frame(&[&payload]);

        let ticks = parse_packet(&frame).unwrap();
        assert_eq!(ticks.len(), 1);
        let t = &ticks[0];
        assert_eq!(t.instrument_token, NSE_TOKEN);
        assert_eq!(t.mode, TickMode::Ltp);
        assert!((t.ltp - 1500.0).abs() < 1e-9);
        assert!(t.ohlc.is_none());
    }

    #[test]
    fn parses_index_quote_packet() {
        // Index OHLC order: high, low, open, close.
        let mut p = Vec::new();
        p.extend_from_slice(&be(NIFTY_TOKEN as i32)); // token
        p.extend_from_slice(&be(2_222_250)); // ltp = 22222.50
        p.extend_from_slice(&be(2_230_000)); // high = 22300.00
        p.extend_from_slice(&be(2_210_000)); // low  = 22100.00
        p.extend_from_slice(&be(2_215_000)); // open = 22150.00
        p.extend_from_slice(&be(2_200_000)); // close= 22000.00
        p.extend_from_slice(&be(7_750)); // change (ignored)
        assert_eq!(p.len(), 28);

        let ticks = parse_packet(&frame(&[&p])).unwrap();
        let t = &ticks[0];
        assert_eq!(t.mode, TickMode::Quote);
        assert!((t.ltp - 22222.5).abs() < 1e-9);
        let o = t.ohlc.unwrap();
        assert!((o.high - 22300.0).abs() < 1e-9);
        assert!((o.low - 22100.0).abs() < 1e-9);
        assert!((o.open - 22150.0).abs() < 1e-9);
        assert!((o.close - 22000.0).abs() < 1e-9);
        // change vs close = (22222.5 - 22000)/22000*100
        assert!((t.change_pct.unwrap() - 1.011363636).abs() < 1e-6);
    }

    #[test]
    fn parses_quote_packet() {
        let mut p = Vec::new();
        p.extend_from_slice(&be(NSE_TOKEN as i32)); // 0 token
        p.extend_from_slice(&be(150_000)); // 4 ltp 1500.00
        p.extend_from_slice(&be(10)); // 8 last qty
        p.extend_from_slice(&be(149_500)); // 12 avg 1495.00
        p.extend_from_slice(&be(1_000_000)); // 16 volume
        p.extend_from_slice(&be(5000)); // 20 buy qty
        p.extend_from_slice(&be(4000)); // 24 sell qty
        p.extend_from_slice(&be(148_000)); // 28 open 1480.00
        p.extend_from_slice(&be(151_000)); // 32 high 1510.00
        p.extend_from_slice(&be(147_500)); // 36 low 1475.00
        p.extend_from_slice(&be(149_000)); // 40 close 1490.00
        assert_eq!(p.len(), 44);

        let t = &parse_packet(&frame(&[&p])).unwrap()[0];
        assert_eq!(t.mode, TickMode::Quote);
        assert!((t.ltp - 1500.0).abs() < 1e-9);
        assert_eq!(t.last_qty, Some(10));
        assert!((t.avg_price.unwrap() - 1495.0).abs() < 1e-9);
        assert_eq!(t.volume, Some(1_000_000));
        assert_eq!(t.buy_qty, Some(5000));
        assert_eq!(t.sell_qty, Some(4000));
        assert!((t.ohlc.unwrap().open - 1480.0).abs() < 1e-9);
    }

    #[test]
    fn parses_full_packet_with_depth() {
        let mut p = Vec::new();
        p.extend_from_slice(&be(NSE_TOKEN as i32)); // 0 token
        p.extend_from_slice(&be(150_000)); // 4 ltp
        p.extend_from_slice(&be(10)); // 8 last qty
        p.extend_from_slice(&be(149_500)); // 12 avg
        p.extend_from_slice(&be(1_000_000)); // 16 volume
        p.extend_from_slice(&be(5000)); // 20 buy qty
        p.extend_from_slice(&be(4000)); // 24 sell qty
        p.extend_from_slice(&be(148_000)); // 28 open
        p.extend_from_slice(&be(151_000)); // 32 high
        p.extend_from_slice(&be(147_500)); // 36 low
        p.extend_from_slice(&be(149_000)); // 40 close
        p.extend_from_slice(&be(0)); // 44 last trade time
        p.extend_from_slice(&be(123_456)); // 48 oi
        p.extend_from_slice(&be(200_000)); // 52 oi day high
        p.extend_from_slice(&be(100_000)); // 56 oi day low
        p.extend_from_slice(&be(1_700_000_000)); // 60 exchange ts
                                                 // depth: 10 levels × 12 bytes
        for lvl in 0..10 {
            // bid prices descend from 1499.x, ask from 1500.x; just make them distinct
            let qty = 100 + lvl as i32;
            let price = 149_900 + lvl as i32 * 10;
            let orders: i16 = 1 + lvl as i16;
            p.extend_from_slice(&be(qty)); // quantity
            p.extend_from_slice(&be(price)); // price
            p.extend_from_slice(&orders.to_be_bytes()); // orders
            p.extend_from_slice(&[0u8, 0u8]); // padding
        }
        assert_eq!(p.len(), 184);

        let t = &parse_packet(&frame(&[&p])).unwrap()[0];
        assert_eq!(t.mode, TickMode::Full);
        assert_eq!(t.oi, Some(123_456));
        assert_eq!(t.oi_day_high, Some(200_000));
        assert_eq!(t.timestamp, ts_from_epoch(1_700_000_000));
        let d = t.depth.as_ref().unwrap();
        // bid[0] is depth entry 0; ask[0] is depth entry 5.
        assert_eq!(d.bids[0].quantity, 100);
        assert!((d.bids[0].price - 1499.0).abs() < 1e-9);
        assert_eq!(d.bids[0].orders, 1);
        assert_eq!(d.asks[0].quantity, 105);
        assert!((d.asks[0].price - 1499.5).abs() < 1e-9);
        assert_eq!(d.best_bid(), Some(1499.0));
        assert_eq!(d.best_ask(), Some(1499.5));
    }

    #[test]
    fn parses_multiple_packets_in_one_frame() {
        let mut ltp = Vec::new();
        ltp.extend_from_slice(&be(NSE_TOKEN as i32));
        ltp.extend_from_slice(&be(150_000));

        let mut idx = Vec::new();
        idx.extend_from_slice(&be(NIFTY_TOKEN as i32));
        idx.extend_from_slice(&be(2_222_250));
        for _ in 0..5 {
            idx.extend_from_slice(&be(2_200_000));
        }
        assert_eq!(idx.len(), 28);

        let ticks = parse_packet(&frame(&[&ltp, &idx])).unwrap();
        assert_eq!(ticks.len(), 2);
        assert_eq!(ticks[0].mode, TickMode::Ltp);
        assert_eq!(ticks[1].instrument_token, NIFTY_TOKEN);
    }

    #[test]
    fn rejects_truncated_payload() {
        // Declares 1 packet of length 8 but provides only 4 bytes.
        let mut bad = Vec::new();
        bad.extend_from_slice(&1u16.to_be_bytes());
        bad.extend_from_slice(&8u16.to_be_bytes());
        bad.extend_from_slice(&be(NSE_TOKEN as i32));
        assert!(parse_packet(&bad).is_err());
    }

    #[test]
    fn rejects_unknown_length() {
        let payload = vec![0u8; 16]; // 16 bytes is not a known mode
        assert!(parse_packet(&frame(&[&payload])).is_err());
    }
}
