use iced::{
    Subscription, Task,
    futures::{SinkExt, Stream, StreamExt, channel::mpsc},
};
use log::info;

pub mod audio;
pub mod bluetooth;
pub mod brightness;
pub mod compositor;
pub mod idle_inhibitor;
pub mod logind;
pub mod mpris;
pub mod network;
pub mod notifications;
pub mod privacy;
pub mod tray;
pub mod upower;
pub mod xdg_icons;

/// The pid of the process behind the D-Bus connection `name`.
pub async fn connection_pid(conn: &zbus::Connection, name: &str) -> anyhow::Result<u32> {
    let dbus = zbus::fdo::DBusProxy::new(conn).await?;

    Ok(dbus
        .get_connection_unix_process_id(name.try_into()?)
        .await?)
}

#[derive(Debug, Clone)]
pub enum ServiceEvent<S: ReadOnlyService> {
    Init(S),
    Update(S::UpdateEvent),
    Error(S::Error),
}

pub trait Service: ReadOnlyService {
    type Command;

    fn command(&mut self, command: Self::Command) -> Task<ServiceEvent<Self>>;
}

pub trait ReadOnlyService: Sized {
    type UpdateEvent;
    type Error: Clone;

    fn update(&mut self, event: Self::UpdateEvent);

    fn subscribe() -> Subscription<ServiceEvent<Self>>;
}

/// Shared subscription body for services whose updates stream starts with the
/// current state: the first item becomes the initial state (emitted as
/// `Init`), every following item is forwarded as `Update`.
pub(crate) async fn init_then_forward<S>(
    output: &mut mpsc::Sender<ServiceEvent<S>>,
    updates: &mut (impl Stream<Item = S::UpdateEvent> + Unpin),
    init: impl FnOnce(S::UpdateEvent) -> S,
    name: &str,
) where
    S: ReadOnlyService,
{
    let Some(data) = updates.next().await else {
        return;
    };
    info!("{name} service initialized");
    let _ = output.send(ServiceEvent::Init(init(data))).await;

    while let Some(data) = updates.next().await {
        let _ = output.send(ServiceEvent::Update(data)).await;
    }
}
