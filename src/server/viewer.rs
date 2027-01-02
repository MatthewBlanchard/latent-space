// Read-only observation surface for the local operator. The existing SDK
// control endpoint is separate and remains loopback-only.
use super::*;
use axum::response::{Html, IntoResponse};

#[path = "../../sdk/generate.rs"]
mod generate;
pub(crate) use generate::SDK;
pub(super) fn routes() -> Router<App> {
    assets("/").route("/watch", get(upgrade::<true>))
}
pub(super) fn assets<S: Clone + Send + Sync + 'static>(entry: &str) -> Router<S> {
    let mut router = Router::new()
        .route(
            entry,
            get(|| async { Html(include_str!("../../viewer/index.html")) }),
        )
        .route(
            "/astraorba-sdk.zip",
            get(|| async {
                (
                    [
                        (axum::http::header::CONTENT_TYPE, "application/zip"),
                        (
                            axum::http::header::CONTENT_DISPOSITION,
                            "attachment; filename=astraorba-sdk.zip",
                        ),
                    ],
                    SDK.as_slice(),
                )
            }),
        );
    macro_rules! asset {
        ($path:literal,$kind:literal) => {
            router = router.route(
                concat!("/", $path),
                get(|| async {
                    (
                        [(axum::http::header::CONTENT_TYPE, $kind)],
                        include_str!(concat!("../../", $path)),
                    )
                        .into_response()
                }),
            );
        };
    }
    asset!("viewer/style.css", "text/css");
    asset!("site/mark.svg", "image/svg+xml");
    asset!("viewer/access.mjs", "text/javascript");
    asset!("viewer/start.mjs", "text/javascript");
    asset!("viewer/main.mjs", "text/javascript");
    asset!("viewer/lists.mjs", "text/javascript");
    asset!("viewer/tactical.mjs", "text/javascript");
    asset!("viewer/asteroids.mjs", "text/javascript");
    asset!("viewer/map.mjs", "text/javascript");
    asset!("viewer/skybox.mjs", "text/javascript");
    asset!("viewer/traffic.mjs", "text/javascript");
    asset!("viewer/orbit.mjs", "text/javascript");
    asset!("examples/fleet.mjs", "text/javascript");
    asset!("examples/market.mjs", "text/javascript");
    asset!("examples/money.mjs", "text/javascript");
    asset!("examples/fields.mjs", "text/javascript");
    asset!("examples/wire.mjs", "text/javascript");
    asset!("examples/client.mjs", "text/javascript");
    asset!("examples/steering.mjs", "text/javascript");
    asset!("examples/galaxy.mjs", "text/javascript");
    asset!("examples/block.mjs", "text/javascript");
    router
}
