//! Type-4 and type-6 update integrity words.
//!
//! Each stored word is the 32-bit complement of a byte sum over one region of
//! the update. The regions come from the container's own header, so no camera
//! model is built in. Offsets below are DAT offsets. "Decoded" sums add each
//! byte XOR 0xff; "raw" sums add the bytes as stored. Verified against the
//! official X100V 3.01, X-E4 2.01, X-T3 5.11, X-T30 2.01 and X-T4 2.12
//! updates: every stored word matches and a reseal of each unmodified file is
//! byte-identical. The same scheme holds for the type-4 containers of the
//! official X10 2.01, X-S1 1.02 and XF1 1.01 updates, over one region. A sum
//! matching does not authenticate a file or show that a camera accepts it.

use crate::{Error, Result, extent, header_value, word};

/// DAT offset of the type-6 inner header (after the 532-byte outer header).
const INNER: usize = 0x214;
/// DAT offset that the inner header's region offsets count from.
const IMAGE: usize = 0x274;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SumBytes {
    /// Sum of each byte XOR 0xff.
    Decoded,
    /// Sum of the bytes as stored.
    Raw,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateSum {
    pub name: &'static str,
    /// DAT offset of the stored word.
    pub stored_at: usize,
    /// DAT offset and size of the summed region.
    pub start: usize,
    pub size: usize,
    pub bytes: SumBytes,
    pub stored: u32,
    pub computed: u32,
}

impl UpdateSum {
    pub fn matches(&self) -> bool {
        self.stored == self.computed
    }
}

fn inner(source: &[u8], index: usize) -> Result<usize> {
    Ok(word(source, INNER + 4 * index)? as usize)
}

/// Read every type-6 integrity word and recompute it from the update bytes.
pub fn update_sums(source: &[u8]) -> Result<Vec<UpdateSum>> {
    header_value(0, "update type", word(source, 0)?.into(), 6)?;
    // Inner word 14 ends the flash image and starts the table segment; word 13
    // carries the same value in X100V 3.01.
    let table = inner(source, 14)?;
    let regions = [
        ("image", 0x20c, 0, table, SumBytes::Decoded),
        ("table", 0x210, table, inner(source, 15)?, SumBytes::Decoded),
        (
            "trailer",
            INNER + 8,
            inner(source, 3)?,
            inner(source, 4)?,
            SumBytes::Decoded,
        ),
        (
            "segment-a",
            INNER + 80,
            inner(source, 18)?,
            inner(source, 19)?,
            SumBytes::Raw,
        ),
        (
            "segment-b",
            INNER + 92,
            inner(source, 21)?,
            inner(source, 22)?,
            SumBytes::Raw,
        ),
    ];
    regions
        .into_iter()
        .map(|(name, stored_at, offset, size, bytes)| {
            let start = IMAGE + offset;
            let data = extent(source, start as u64, size as u64)?;
            let sum = data.iter().fold(0u32, |sum, &byte| {
                sum.wrapping_add(u32::from(match bytes {
                    SumBytes::Decoded => byte ^ 0xff,
                    SumBytes::Raw => byte,
                }))
            });
            Ok(UpdateSum {
                name,
                stored_at,
                start,
                size,
                bytes,
                stored: word(source, stored_at)?,
                computed: !sum,
            })
        })
        .collect()
}

/// Rewrite every type-6 integrity word from the current update bytes. No
/// stored word lies inside a summed region, so one pass is final.
pub fn reseal_update_sums(source: &mut [u8]) -> Result<Vec<UpdateSum>> {
    let sums = update_sums(source)?;
    for sum in &sums {
        source[sum.stored_at..sum.stored_at + 4].copy_from_slice(&sum.computed.to_le_bytes());
    }
    Ok(sums)
}

/// The type-4 container's single integrity word, at DAT offset 0x20c.
pub const TYPE4_SUM_WORD: usize = 0x20c;
/// The type-4 payload's start, at DAT offset 0x25c.
pub const TYPE4_PAYLOAD: usize = 0x25c;
/// The type-4 header word holding the payload's end, at DAT offset 0x240.
pub const TYPE4_PAYLOAD_END: usize = 0x240;

/// The type-4 integrity word: the 32-bit complement of a byte sum over the
/// payload and the tail record, with each byte taken XOR 0xff.
///
/// The extent runs from the payload's start to the tail record's end, which is
/// the payload's end plus the header's own size, so its length is the
/// payload's end. The trailing entry list and the header itself are outside
/// it. The payload is stored inverted, so the sum is over the bytes as they
/// decode, not as they are stored.
///
/// Verified against the official X10 2.01, X-S1 1.02 and XF1 1.01 updates:
/// every stored word matches, and a reseal of each unmodified file is
/// byte-identical. A sum matching does not authenticate a file or show that a
/// camera accepts it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Type4Sum {
    /// DAT offset of the stored word.
    pub stored_at: usize,
    /// DAT offset and size of the summed region.
    pub start: usize,
    pub size: usize,
    /// The stored word.
    pub stored: u32,
    /// The value the region sums to.
    pub computed: u32,
}

impl Type4Sum {
    pub fn matches(&self) -> bool {
        self.stored == self.computed
    }
}

/// Read the type-4 integrity word and recompute it from the update bytes.
pub fn type4_sum(source: &[u8]) -> Result<Type4Sum> {
    header_value(0, "update type", word(source, 0)?.into(), 4)?;
    let payload_end = word(source, TYPE4_PAYLOAD_END)? as usize;
    let end = payload_end
        .checked_add(TYPE4_PAYLOAD)
        .ok_or(Error::Overflow {
            offset: TYPE4_PAYLOAD_END as u64,
            size: TYPE4_PAYLOAD as u64,
        })?;
    let region = extent(source, TYPE4_PAYLOAD as u64, (end - TYPE4_PAYLOAD) as u64)?;
    let sum = region.iter().fold(0u32, |sum, &byte| {
        sum.wrapping_add(u32::from(byte ^ 0xff))
    });
    Ok(Type4Sum {
        stored_at: TYPE4_SUM_WORD,
        start: TYPE4_PAYLOAD,
        size: end - TYPE4_PAYLOAD,
        stored: word(source, TYPE4_SUM_WORD)?,
        computed: !sum,
    })
}

/// Rewrite the type-4 integrity word from the current update bytes. The
/// stored word lies outside the summed region, so one pass is final.
pub fn reseal_type4_sum(source: &mut [u8]) -> Result<Type4Sum> {
    let sum = type4_sum(source)?;
    source[sum.stored_at..sum.stored_at + 4].copy_from_slice(&sum.computed.to_le_bytes());
    Ok(sum)
}
