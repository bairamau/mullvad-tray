use std::collections::HashMap;
use zbus::zvariant::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Urgency {
    Low = 0,
    Normal = 1,
    Critical = 2,
}

/// Sends a Freedesktop desktop notification via the session D-Bus without extra crates.
/// Returns the server-assigned notification ID on success.
pub async fn send(summary: &str, body: &str, icon: &str, urgency: Urgency) -> Option<u32> {
    send_replacing(0, summary, body, icon, urgency).await
}

/// Sends a Freedesktop desktop notification, replacing `replaces_id` if non-zero.
/// Returns the server-assigned notification ID on success.
pub async fn send_replacing(
    replaces_id: u32,
    summary: &str,
    body: &str,
    icon: &str,
    urgency: Urgency,
) -> Option<u32> {
    let Ok(conn) = zbus::Connection::session().await else {
        return None;
    };

    let mut hints: HashMap<&str, Value<'_>> = HashMap::new();
    hints.insert("urgency", Value::U8(urgency as u8));
    hints.insert("category", Value::from("network"));
    hints.insert("desktop-entry", Value::from("mullvad-tray"));

    let actions: Vec<&str> = Vec::new();
    let reply = conn
        .call_method(
            Some("org.freedesktop.Notifications"),
            "/org/freedesktop/Notifications",
            Some("org.freedesktop.Notifications"),
            "Notify",
            &(
                "Mullvad Tray",
                replaces_id,
                icon,
                summary,
                body,
                actions,
                hints,
                5000i32,
            ),
        )
        .await
        .ok()?;

    reply.body().deserialize::<u32>().ok().filter(|&id| id != 0)
}

/// Closes a previously sent desktop notification if it is still open.
pub async fn close(id: u32) {
    if id == 0 {
        return;
    }
    let Ok(conn) = zbus::Connection::session().await else {
        return;
    };
    let _ = conn
        .call_method(
            Some("org.freedesktop.Notifications"),
            "/org/freedesktop/Notifications",
            Some("org.freedesktop.Notifications"),
            "CloseNotification",
            &(id,),
        )
        .await;
}
