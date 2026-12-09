//! Read a camera's ff80 identity from a camera in service mode.
//!
//! The camera must already be in service mode: hold the shutter and the
//! selector's up direction while switching it on, with the cable connected.
//!
//! usage: ff80_info
use fujimod_usb::{
    connection::{Connection, DeviceFilter, TransferOptions},
    ff80::commands::info::InfoSelector,
};
use std::{num::NonZeroU32, time::Duration};

fn main() -> Result<(), String> {
    futures_lite::future::block_on(run())
}

async fn run() -> Result<(), String> {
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
    println!("interfaces: {interfaces:?}");
    let selection = interfaces.first().copied().ok_or("no bulk interface")?;
    let connection = Connection::open(
        &device,
        selection,
        TransferOptions {
            timeout: Duration::from_secs(5),
            max_reply_bytes: NonZeroU32::new(4096).unwrap(),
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
    for selector in [
        InfoSelector::Vendor,
        InfoSelector::Manufacturer,
        InfoSelector::Product,
        InfoSelector::InternalVersion,
        InfoSelector::DeviceType,
        InfoSelector::Serial,
        InfoSelector::Framework,
    ] {
        match session.device_info(selector).await {
            Ok(info) => println!("{selector:?}: {}", info.text),
            Err(error) => println!("{selector:?}: error {error}"),
        }
    }
    session.close().await.map_err(|error| error.to_string())?;
    Ok(())
}
