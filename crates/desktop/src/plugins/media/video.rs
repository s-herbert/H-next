//! Video stage context and opt-in inspection.
use super::*;
pub(super) fn context(
    video: &Deck,
    o: &mut h_call::prompt::Observations,
    paused: bool,
    fullscreen: bool,
) {
    describe(video, "video", "playlist", o, paused);
    let values = &mut o.values;
    let list = &video.list;
    values.insert(
        "video.fullscreen".into(),
        (fullscreen && !list.items.is_empty()).to_string(),
    );
    values.insert(
        "video.loop".into(),
        if list.repeat == Repeat::Off {
            "off"
        } else {
            "on"
        }
        .into(),
    );
}
use crate::tools::Entry;
use actions::FRAME;
use h_sdk::Tool;
pub(super) fn entries(id: u64) -> [Entry; 2] {
    [actions::controls(Member::Video,id),Entry{package:Member::Video.id().into(),activation:id,spec:Tool{
        name:FRAME.into(),description:"Pause the current video and request one source frame. Wait for the image before describing it.".into(),
        fields:Default::default(),any_of:vec![],replayable:false,
    }}]
}
