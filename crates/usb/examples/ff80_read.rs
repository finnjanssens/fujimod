//! Read a camera's memory in service mode.
//!
//! The camera must already be in service mode: hold the shutter and the
//! selector's up direction while switching it on, with the cable connected.
//!
//! The EXR Processor service refuses a debug read while its USB debug flag is
//! clear, so the flag is set for the duration of the read and restored after.
//!
//! usage: ff80_read ADDRESS LENGTH [OUTPUT]
//!
//! ADDRESS and LENGTH are decimal. OUTPUT receives the bytes; without it the
//! read is summarised by its SHA-256 only.
use fujimod_usb::{
    connection::{Connection, DeviceFilter, TransferOptions},
    ff80::{
        Session,
        commands::{
            configuration::{ConfigurationLocation, ConfigurationView, ReadConfiguration, WriteConfiguration},
            memory::{Address, DebugMemoryLimits, MemoryRange, ReadMemory},
        },
    },
    trace::Trace,
};
use sha2::{Digest, Sha256};
use std::{num::NonZeroU32, time::Duration};

/// The camera's own limits are unknown without its firmware definition; the
/// session reports the packet size the camera advertises, and a read longer
/// than that is refused.
const CHUNK: u32 = 256;

/// The configuration byte that enables the USB debug service.
const USB_DEBUG: u32 = 0xf7;

fn main() -> Result<(), String> {
    futures_lite::future::block_on(run())
}

async fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let usage = "usage: ff80_read ADDRESS LENGTH [OUTPUT]";
    let address = args
        .first()
        .ok_or(usage)?
        .parse::<u32>()
        .map_err(|error| error.to_string())?;
    let length = args
        .get(1)
        .ok_or(usage)?
        .parse::<u32>()
        .map_err(|error| error.to_string())?;
    let output = args.get(2).cloned();

    let devices = fujimod_usb::connection::discover(DeviceFilter::Fujifilm)
        .await
        .map_err(|error| error.to_string())?;
    for device in &devices {
        println!(
            "device {:04x}:{:04x} bus {} address {} product {:?}",
            device.vendor_id(),
            device.product_id(),
            device.bus_id(),
            device.device_address(),
            device.product_string()
        );
    }
    let device = devices
        .into_iter()
        .find(|device| device.product_id() == 0xff80)
        .ok_or("no camera in service mode (04cb:ff80)")?;
    let interfaces = fujimod_usb::connection::interfaces(&device)
        .await
        .map_err(|error| error.to_string())?;
    let selection = interfaces.first().copied().ok_or("no bulk interface")?;
    let connection = Connection::open(
        &device,
        selection,
        TransferOptions {
            timeout: Duration::from_secs(10),
            max_reply_bytes: NonZeroU32::new(CHUNK * 2).unwrap(),
        },
    )
    .await
    .map_err(|error| error.to_string())?;
    let trace = Trace::new(NonZeroU32::new(512).unwrap(), NonZeroU32::new(1 << 20).unwrap());
    // Clear a session left open by an earlier exchange before opening
    // one; the camera refuses a second session while one is open.
    let mut connection = connection;
    println!("reclaimed: {}", connection.reclaim_session().await.map_err(|error| error.to_string())?);
    let mut session = connection
        .begin_session(Some(trace.clone()))
        .await
        .map_err(|error| error.to_string())?;
    // Close the session even when the read fails: the camera refuses a second
    // session while one is open, so a failed read would otherwise wedge it
    // until it is switched off and on again.
    let result = read(&mut session, address, length).await;
    let _ = session.close().await;
    let bytes = match result {
        Ok(bytes) => bytes,
        Err(error) => {
            // The camera answers a refused command with its own status words;
            // the trace holds the raw reply the decoder rejected.
            print_trace(&trace);
            return Err(error);
        }
    };

    let digest = hex(&Sha256::digest(&bytes));
    println!("{address:08x} +{length} = sha256 {digest}");
    if let Some(path) = output {
        std::fs::write(&path, &bytes).map_err(|error| error.to_string())?;
        println!("wrote {} bytes to {path}", bytes.len());
    }
    Ok(())
}

/// The USB debug flag, in the RAM view of the configuration.
fn flag_location() -> ConfigurationLocation {
    ConfigurationLocation {
        view: ConfigurationView::Ram,
        page: 0,
        offset: USB_DEBUG,
    }
}

async fn read(session: &mut Session, address: u32, length: u32) -> Result<Vec<u8>, String> {
    let limit = NonZeroU32::new(u32::MAX).unwrap();
    let previous = session
        .read_configuration(ReadConfiguration::new(flag_location(), NonZeroU32::new(1).unwrap(), limit).map_err(|error| error.to_string())?)
        .await
        .map_err(|error| error.to_string())?;
    let previous = previous.first().copied().unwrap_or(0);
    println!("usb debug flag was {previous}");
    if previous != 1 {
        session
            .write_configuration(
                WriteConfiguration::new(flag_location(), vec![1], limit)
                    .map_err(|error| error.to_string())?,
            )
            .await
            .map_err(|error| error.to_string())?;
    }

    let limits = DebugMemoryLimits {
        read: NonZeroU32::new(u32::MAX).unwrap(),
        write: NonZeroU32::new(u32::MAX).unwrap(),
    };
    let mut bytes = Vec::with_capacity(length as usize);
    let mut done = 0u32;
    while done < length {
        let chunk = CHUNK.min(length - done);
        let range = MemoryRange::new(Address(address + done), NonZeroU32::new(chunk).unwrap())
            .map_err(|error| error.to_string())?;
        let request = ReadMemory::new(range, limits).map_err(|error| error.to_string())?;
        let mut reply = session
            .read_memory(request)
            .await
            .map_err(|error| error.to_string())?;
        reply.truncate(chunk as usize);
        bytes.extend_from_slice(&reply);
        done += chunk as u32;
        println!("read {done} of {length} bytes");
    }

    if previous != 1 {
        let _ = session
            .write_configuration(
                WriteConfiguration::new(flag_location(), vec![previous], limit)
                    .map_err(|error| error.to_string())?,
            )
            .await;
    }
    Ok(bytes)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Print the recorded transfers and protocol exchanges in order.
fn print_trace(trace: &Trace) {
    let batch = trace.drain();
    for event in batch.protocol_events {
        println!(
            "protocol seq {} command {:#010x}: {}",
            event.sequence,
            event.command,
            hex(event.action.data())
        );
    }
    for event in batch.events {
        println!(
            "transfer {} endpoint {:?}: {}",
            event.transfer,
            event.endpoint,
            hex(event.action.data())
        );
    }
}
