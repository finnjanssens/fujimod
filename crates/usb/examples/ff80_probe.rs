//! Map a camera's ff80 command dispatch in service mode.
//!
//! The camera must already be in service mode: hold the shutter and the
//! selector's up direction while switching it on, with the cable connected.
//!
//! Every probe uses the raw research request, which validates only the common
//! header. A command the camera does not know answers with its own status
//! words, so the whole dispatch can be walked without ending the session.
//!
//! usage: ff80_probe [COMMAND]
//!
//! COMMAND defaults to 0x200001, the debug dispatch. The function codes 0 to
//! 8 are tried with the parameters of a RAM read.
use fujimod_usb::{
    connection::{Connection, DeviceFilter, TransferOptions},
    ff80::commands::research::{CommandCode, Request},
};
use std::{num::NonZeroU32, time::Duration};

/// The reply a RAM read carries: header, parameters and the data.
const REPLY: u32 = 36 + 16;

fn main() -> Result<(), String> {
    futures_lite::future::block_on(run())
}

async fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let command = args
        .first()
        .map(|value| u32::from_str_radix(value.trim_start_matches("0x"), 16))
        .transpose()
        .map_err(|error| error.to_string())?
        .unwrap_or(0x200001);

    let devices = fujimod_usb::connection::discover(DeviceFilter::Fujifilm)
        .await
        .map_err(|error| error.to_string())?;
    for device in &devices {
        println!(
            "device {:04x}:{:04x} product {:?}",
            device.vendor_id(),
            device.product_id(),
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
            max_reply_bytes: NonZeroU32::new(REPLY * 4).unwrap(),
        },
    )
    .await
    .map_err(|error| error.to_string())?;
    // Clear a session left open by an earlier exchange before opening
    // one; the camera refuses a second session while one is open.
    let mut connection = connection;
    println!("reclaimed: {}", connection.reclaim_session().await.map_err(|error| error.to_string())?);
    let mut session = connection
        .begin_session(None)
        .await
        .map_err(|error| error.to_string())?;

    for function in 0..=8u32 {
        let mut body = Vec::with_capacity(20);
        body.extend_from_slice(&function.to_le_bytes());
        // Parameters of a RAM read: address and length, the rest zero.
        body.extend_from_slice(&0u32.to_le_bytes());
        body.extend_from_slice(&0u32.to_le_bytes());
        body.extend_from_slice(&0x8000_0000u32.to_le_bytes());
        body.extend_from_slice(&16u32.to_le_bytes());
        let request = Request::new(
            CommandCode(command),
            body,
            NonZeroU32::new(REPLY).unwrap(),
        )
        .map_err(|error| error.to_string())?;
        match session.research_command(&request).await {
            Ok(reply) => {
                let raw = reply.raw();
                let words: Vec<u32> = raw
                    .chunks_exact(4)
                    .take(8)
                    .map(|chunk| u32::from_le_bytes(chunk.try_into().unwrap()))
                    .collect();
                println!(
                    "function {function}: status {:?} words {:08x?}",
                    reply.status, words
                );
            }
            Err(error) => println!("function {function}: error {error}"),
        }
    }
    let _ = session.close().await;
    Ok(())
}
