use std::collections::HashMap;
use zbus::zvariant::Value;

#[derive(Debug, Clone, Copy)]
pub enum Urgency {
    Low = 0,
    Normal = 1,
    Critical = 2,
}

/// Sends a Freedesktop desktop notification via the session D-Bus without extra crates.
pub async fn send(summary: &str, body: &str, icon: &str, urgency: Urgency) {
    let Ok(conn) = zbus::Connection::session().await else {
        return;
    };

    let mut hints: HashMap<&str, Value<'_>> = HashMap::new();
    hints.insert("urgency", Value::U8(urgency as u8));
    hints.insert("category", Value::from("network"));

    let actions: Vec<&str> = Vec::new();
    let _ = conn
        .call_method(
            Some("org.freedesktop.Notifications"),
            "/org/freedesktop/Notifications",
            Some("org.freedesktop.Notifications"),
            "Notify",
            &(
                "Mullvad Tray",
                0u32,
                icon,
                summary,
                body,
                actions,
                hints,
                5000i32,
            ),
        )
        .await;
}
