//! GSSH/6 consumer envelope: pinned static-player/1 over GSSH/4-live.
//! The shared handoff stays immutable, with its digest and exact UTF-8 origins.
use goya_lang::{
    handoff::{self, SemanticHandoffV2},
    CellKind, SceneCell, SourceRange,
};
use std::collections::BTreeSet;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    pub code: &'static str,
    pub range: SourceRange,
    pub message: String,
}
impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} bytes {}..{}: {}",
            self.code, self.range.start, self.range.end, self.message
        )
    }
}
impl std::error::Error for Refusal {}

pub fn admit(source: &str, notifications: bool) -> Result<SemanticHandoffV2, Refusal> {
    if source.len() > 1024 * 1024 {
        return Err(Refusal {
            code: "VVFA-GSSH6-E007",
            range: SourceRange {
                start: 0,
                end: source.len(),
            },
            message: "Scene exceeds the 1MiB consumer admission budget".into(),
        });
    }
    let handoff = handoff::admit_v4_live(source).map_err(|e| Refusal {
        code: e.code,
        range: e.range,
        message: e.name,
    })?;
    let parsed = handoff.parsed();
    for entry in &parsed.entries {
        if !matches!(
            entry.kind.as_str(),
            "ontology" | "cell" | "button" | "input" | "iden" | "property"
        ) {
            return Err(Refusal {
                code: "VVFA-GSSH6-E001",
                range: entry.range,
                message: format!(
                    "{} is outside static-player/1; it is not executed or discarded",
                    entry.kind
                ),
            });
        }
        if entry.kind == "property"
            && !matches!(
                handoff::canonical_property(&entry.name).as_str(),
                "id" | "position_p" | "extent_p" | "fill" | "text" | "text_size_p"
            )
        {
            return Err(Refusal {
                code: "VVFA-GSSH6-E002",
                range: entry.range,
                message: format!(
                    "Property {} is not implemented by the player renderer",
                    entry.name
                ),
            });
        }
    }
    let mut names = BTreeSet::new();
    fn walk(
        cell: &SceneCell,
        notifications: bool,
        h: &SemanticHandoffV2,
        names: &mut BTreeSet<String>,
    ) -> Result<(), Refusal> {
        let id = cell.authored_id.as_deref().unwrap_or("");
        let range = h
            .origin(&handoff::Origin::Element(id.into()))
            .unwrap_or(SourceRange { start: 0, end: 0 });
        let expected = if notifications {
            if cell.name == "notices" {
                "notices.root".into()
            } else {
                format!("notices.{}", cell.name)
            }
        } else {
            format!("player.{}", cell.name)
        };
        if id != expected || !names.insert(cell.name.clone()) {
            return Err(Refusal {
                code: "VVFA-GSSH6-E003",
                range,
                message: "Host binding names and authored IDs must agree and be unique".into(),
            });
        }
        let bound = if notifications {
            (0..3).any(|i| cell.name == format!("notice_dismiss_{i}"))
        } else {
            matches!(
                cell.name.as_str(),
                "play"
                    | "stop"
                    | "previous"
                    | "next"
                    | "back"
                    | "forward"
                    | "mute"
                    | "repeat"
                    | "shuffle"
                    | "scale"
                    | "home"
                    | "up"
                    | "refresh"
                    | "page_previous"
                    | "page_next"
                    | "open"
                    | "play_selected"
                    | "path_go"
                    | "help"
                    | "minimize"
                    | "maximize"
                    | "close"
                    | "timeline"
                    | "volume"
            ) || (0..10).any(|i| cell.name == format!("row_{i}"))
        };
        let input = matches!(cell.name.as_str(), "path_input" | "filter_input") && !notifications;
        if notifications
            && cell.name == "notices"
            && (cell.fill.is_some() || cell.text.is_some() || cell.text_size_p.is_some())
        {
            let property = if cell.fill.is_some() {
                "fill"
            } else if cell.text.is_some() {
                "text"
            } else {
                "text_size_p"
            };
            let range = h
                .origin(&handoff::Origin::Property {
                    element: id.into(),
                    property: property.into(),
                })
                .unwrap_or(range);
            return Err(Refusal {
                code: "VVFA-GSSH6-E002",
                range,
                message: "The notification root is a transparent structural container".into(),
            });
        }
        if cell.iden.is_some() && !input {
            return Err(Refusal {
                code: "VVFA-GSSH6-E002",
                range,
                message: "Identity metadata is implemented only on the two host-bound text inputs"
                    .into(),
            });
        }
        if (cell.kind == CellKind::Button && !bound)
            || (bound && cell.kind != CellKind::Button)
            || (cell.is_input && !input)
            || (input && cell.kind != CellKind::Input)
        {
            return Err(Refusal {
                code: "VVFA-GSSH6-E004",
                range,
                message: "Interactive element has no implemented host binding".into(),
            });
        }
        for (name, value) in [("position_p", cell.position_p), ("extent_p", cell.extent_p)] {
            if value.is_some_and(|v| v.z != 0.) {
                let range = h
                    .origin(&handoff::Origin::Property {
                        element: id.into(),
                        property: name.into(),
                    })
                    .unwrap_or(range);
                return Err(Refusal {
                    code: "VVFA-GSSH6-E005",
                    range,
                    message: "This consumer implements 2D geometry only".into(),
                });
            }
        }
        for child in &cell.children {
            walk(child, notifications, h, names)?;
        }
        Ok(())
    }
    walk(&parsed.scene.root, notifications, &handoff, &mut names)?;
    let expected: &[&str] = if notifications {
        &[
            "notices",
            "notice_bg_0",
            "notice_title_0",
            "notice_message_0",
            "notice_dismiss_0",
            "notice_bg_1",
            "notice_title_1",
            "notice_message_1",
            "notice_dismiss_1",
            "notice_bg_2",
            "notice_title_2",
            "notice_message_2",
            "notice_dismiss_2",
        ]
    } else {
        &[
            "window",
            "path_input",
            "filter_input",
            "row_0",
            "row_1",
            "row_2",
            "row_3",
            "row_4",
            "row_5",
            "row_6",
            "row_7",
            "row_8",
            "row_9",
            "timeline",
            "volume",
            "play",
            "stop",
            "previous",
            "next",
            "back",
            "forward",
            "repeat",
            "shuffle",
            "mute",
            "scale",
            "open",
            "play_selected",
            "path_go",
            "home",
            "up",
            "refresh",
            "page_previous",
            "page_next",
            "help",
            "minimize",
            "maximize",
            "close",
        ]
    };
    if let Some(missing) = expected.iter().find(|name| !names.contains(**name)) {
        let range = parsed
            .entries
            .iter()
            .find(|e| e.kind == "ontology")
            .map(|e| e.range)
            .unwrap_or(SourceRange {
                start: 0,
                end: source.len(),
            });
        return Err(Refusal {
            code: "VVFA-GSSH6-E006",
            range,
            message: format!("Required host-bound element is missing: {missing}"),
        });
    }
    Ok(handoff)
}
