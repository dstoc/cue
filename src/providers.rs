use calloop::channel::{self, Channel};
use cue::palette::{Action, Item};

/// The prototype snapshot keeps the overlay usable without desktop providers.
pub fn samples() -> Channel<Vec<Item>> {
    let (sender, receiver) = channel::channel();
    // If the worker cannot start, dropping its sender reports a closed channel.
    let _ = std::thread::Builder::new()
        .name("cue-samples".into())
        .spawn(move || {
            let scope = "Sample results";
            let mut items = vec![Item::new("samples", scope, "", Action::Scope(scope.into()))];
            for n in 1..=24 {
                let mut item = Item::new(
                    n.to_string(),
                    format!("Sample {n:02}"),
                    scope,
                    Action::Dismiss,
                );
                item.alternatives.push((
                    "Search in Sample results".into(),
                    Action::Scope(scope.into()),
                ));
                items.push(item);
            }
            let _ = sender.send(items);
        });
    receiver
}
