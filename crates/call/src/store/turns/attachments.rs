use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
const REQUEST_MEDIA: usize = 64 * 1024 * 1024;
const FULL: Error = Error::Invalid(
    "The selected context has more than 64 MiB of attachments. Set a shorter history or attachment lifetime before sending.",
);

#[derive(Default, Clone)]
pub(super) struct Media {
    files: BTreeMap<Id, (String, Arc<Vec<u8>>)>,
    text_only: bool,
}
impl std::fmt::Debug for Media {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Media")
            .field("count", &self.files.len())
            .finish()
    }
}
impl Store {
    /// Use the visible branch before inserting history blocks, welcome text or
    /// other prompt instructions. No media bytes are needed to preview a prompt.
    pub(super) fn link_media(
        &self,
        history: &mut [Part],
        mut expiry: usize,
        inherited: Option<(Id, Id)>,
    ) -> Result<()> {
        let mut later = 0;
        let mut eligible = BTreeMap::new();
        for (i, p) in history.iter_mut().enumerate().rev() {
            if let Some((last, parent)) = inherited
                && p.original == Some(last)
            {
                let limit: u32 = self.0.query_row(
                    "SELECT coalesce((SELECT expiry FROM call_state WHERE conversation=?),0)",
                    [parent],
                    |r| r.get(0),
                )?;
                if limit > 0 && (expiry == 0 || (limit as usize) < expiry) {
                    expiry = limit as usize;
                }
            }
            if expiry > 0 && later > expiry {
                for round in &mut p.rounds {
                    round.attachments.clear();
                }
                continue;
            }
            if let Some(id) = p.original {
                eligible.insert(id, i);
            }
            if p.role == Role::User {
                later += 1;
            }
        }
        if eligible.is_empty() {
            return Ok(());
        }
        let ids = encode(&eligible.keys().collect::<Vec<_>>())?;
        let mut stmt=self.0.prepare_cached(
            "SELECT message,attachment FROM json_each(?) j JOIN attached a ON a.message=j.value ORDER BY a.attachment")?;
        let mut rows = stmt.query([ids])?;
        while let Some(row) = rows.next()? {
            let id: Id = row.get(0)?;
            history[eligible[&id]].attachments.push(row.get(1)?);
        }
        Ok(())
    }
    pub(super) fn freeze_media(&self, parts: &[Part], text_only: bool) -> Result<Media> {
        let mut media = Media {
            text_only,
            ..Media::default()
        };
        self.add_media(&mut media, parts)?;
        Ok(media)
    }
    pub(super) fn add_media(&self, media: &mut Media, parts: &[Part]) -> Result<()> {
        let ids = parts
            .iter()
            .flat_map(|p| {
                p.attachments
                    .iter()
                    .chain(p.rounds.iter().flat_map(|r| r.attachments.iter()))
                    .copied()
            })
            .collect::<BTreeSet<_>>();
        let mut left = media.remaining();
        // Ask SQLite for the length before allocating or copying the blob.
        // A steer can refer to files already held by the accepted turn.
        // A text-only model can pick up a conversation with large
        // attachments without ever reading those files out of SQLite.
        let mut stmt=self.0.prepare_cached(if media.text_only {
            "SELECT mime,0,x'' FROM attachment WHERE id=?2"
        } else {
            "SELECT mime,length(bytes),CASE WHEN length(bytes)<=? THEN bytes END FROM attachment WHERE id=?"
        })?;
        for id in ids {
            if media.files.contains_key(&id) {
                continue;
            }
            let (mime, size, data): (String, u32, Option<Vec<u8>>) = stmt
                .query_row(params![left as i64, id], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?))
                })?;
            left = left.checked_sub(size as usize).ok_or(FULL)?;
            media.files.insert(id, (mime, Arc::new(data.ok_or(FULL)?)));
        }
        Ok(())
    }
}
impl Attempt {
    pub fn check_steer(&self, input: &DraftInput, chat_video: bool) -> Result<()> {
        let mut left = self.media.remaining();
        for (mime, data) in &input.files {
            if self.generation().text_only {
                media_type(mime)?;
                continue;
            }
            left = left.checked_sub(data.len()).ok_or(FULL)?;
            let video = match self.route().protocol.as_str() {
                "chat" | "openrouter" => chat_video,
                "gemini" => true,
                _ => false,
            };
            if let Some(cap) = self
                .generation()
                .router
                .as_ref()
                .and_then(|r| r.capabilities)
                && (if media_type(mime)? == "video_url" {
                    !cap.video
                } else {
                    !cap.images
                })
            {
                return Err(Error::Invalid(
                    "This model does not list support for the queued attachment",
                ));
            }
            if media_type(mime)? == "video_url" && !video {
                return Err(Error::Invalid(
                    "The current model cannot accept video for a steer. Recall the queued message to edit it.",
                ));
            }
        }
        Ok(())
    }
}
fn media_type(mime: &str) -> Result<&'static str> {
    match mime {
        "image/jpeg" | "image/png" | "image/gif" | "image/webp" => Ok("image_url"),
        "video/mp4" | "video/mpeg" | "video/webm" | "video/mov" | "video/avi" | "video/x-flv"
        | "video/mpg" | "video/wmv" | "video/3gpp" => Ok("video_url"),
        _ => Err(Error::Invalid("unsupported attachment type")),
    }
}
impl Media {
    fn remaining(&self) -> usize {
        REQUEST_MEDIA.saturating_sub(self.files.values().map(|(_, b)| b.len()).sum())
    }
    pub(super) fn chat_content(&self, p: &Part) -> Result<Value> {
        use serde_json::json;
        if self.text_only {
            let mut labels = vec![];
            for id in &p.attachments {
                let (mime, _) = self
                    .files
                    .get(id)
                    .ok_or(Error::Invalid("missing attachment"))?;
                labels.push(if media_type(mime)? == "image_url" {
                    "[image attachment omitted]"
                } else {
                    "[video attachment omitted]"
                });
            }
            let mut content = labels.join("\n");
            if !p.text.trim().is_empty() {
                content.push_str("\n\n");
                content.push_str(&p.text);
            }
            return Ok(Value::String(content));
        }
        let mut content = vec![];
        for id in &p.attachments {
            let (mime, bytes) = self
                .files
                .get(id)
                .ok_or(Error::Invalid("missing attachment"))?;
            let field = media_type(mime)?;
            let mut uri = format!("data:{mime};base64,");
            STANDARD.encode_string(bytes.as_slice(), &mut uri);
            let mut item = json!({"type":field,(field):{}});
            item[field]["url"] = Value::String(uri);
            content.push(item);
        }
        if !p.text.trim().is_empty() {
            content.push(json!({"type":"text","text":p.text}));
        }
        Ok(Value::Array(content))
    }
}

/// Consent covers one observation on one immediate follow-up only.
pub(super) struct Observation(pub Vec<u8>);
impl std::fmt::Debug for Observation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("<source image>")
    }
}
impl Observation {
    pub fn message(&self) -> Value {
        let uri = format!("data:image/png;base64,{}", STANDARD.encode(&self.0));
        serde_json::json!({"role":"user","content":[
            {"type":"image_url","image_url":{"url":uri}},
            {"type":"text","text":"Captured video frame."}
        ]})
    }
}
