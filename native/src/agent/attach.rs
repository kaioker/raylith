//! What goes along with a message besides its text: files from this computer (picked
//! with Attach, or dropped on the conversation), files on the host (`attach` in a
//! terminal) and pieces of the terminal, each a chip over the message box until it's sent.

use crate::buttons;
use super::*;

/// An image going along with the next message.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub(super) struct Attachment {
    name: String,
    pub(super) media: String,
    pub(super) data: String,
}

/// The biggest picture sent in the message itself; a bigger one is a file like any other.
const IMAGE_MAX: u64 = 5 * 1024 * 1024;

pub(super) fn image_type(p: &std::path::Path) -> Option<&'static str> {
    match p.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "gif" => Some("image/gif"),
        "webp" => Some("image/webp"),
        _ => None,
    }
}

/// Which list a chip stands for something in.
#[derive(Clone, Copy)]
enum Kind {
    Snippet,
    Image,
    Upload,
}

impl AgentPane {
    pub(super) fn has_attached(&self) -> bool {
        !self.images.is_empty() || !self.snippets.is_empty() || !self.uploads.is_empty()
    }

    /// Asks for files on this computer, and attaches them.
    pub fn pick_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // folders too, where one dialog can offer both
        let directories = cx.can_select_mixed_files_and_dirs();
        let picked = cx.prompt_for_paths(PathPromptOptions { files: true, directories, multiple: true, prompt: Some("Attach".into()) });
        self._tasks.push(cx.spawn_in(window, async move |this, cx| {
            let res = picked.await;
            // a closed pane has nothing to attach to
            let _ = this.update_in(cx, |this, window, cx| match res {
                Ok(Ok(Some(paths))) => this.attach(paths, window, cx),
                Ok(Err(e)) => {
                    this.error(format!("Couldn't open the file browser: {e}"));
                    cx.notify();
                }
                Ok(Ok(None)) | Err(_) => {} // cancelled
            });
        }));
    }

    /// Images go in the message itself; anything else is put in the
    /// project's .raylith on the host, where the agent reads it.
    pub fn attach(&mut self, paths: Vec<std::path::PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        let (images, rest): (Vec<_>, Vec<_>) = paths.into_iter().partition(|p| {
            image_type(p).is_some() && std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.len() <= IMAGE_MAX)
        });
        for p in images {
            self.attach_image(p, cx);
        }
        if !rest.is_empty() {
            self.upload(rest, cx);
        }
        self.focus(window, cx);
    }

    fn attach_image(&mut self, p: std::path::PathBuf, cx: &mut Context<Self>) {
        let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let media = image_type(&p).unwrap_or("image/png").to_string();
        self._tasks.push(cx.spawn(async move |this, cx| {
            let bytes = cx.background_spawn(async move { std::fs::read(p) }).await;
            let _ = this.update(cx, |this, cx| {
                use base64::Engine as _;
                match bytes {
                    Ok(b) => this.images.push(Attachment { name, media, data: base64::engine::general_purpose::STANDARD.encode(b) }),
                    Err(e) => this.error(format!("Couldn't read {name}: {e}")),
                }
                this.note_draft(cx);
                cx.notify();
            });
        }));
    }

    fn upload(&mut self, tops: Vec<std::path::PathBuf>, cx: &mut Context<Self>) {
        let dir = format!(".raylith/attachments/{}", stamp());
        // no spaces, so its path reads as one word
        let safe = |s: &str| s.split_whitespace().collect::<Vec<_>>().join("-");
        let (items, names) = crate::upload::collect(&tops, &dir, safe);
        let total = items.len();
        if total == 0 {
            return;
        }
        self.uploads_going += 1;
        self.uploading = Some(format!("Uploading {total} file{}…", if total == 1 { "" } else { "s" }));
        cx.notify();
        let rpc = self.rpc.clone();
        self._tasks.push(cx.spawn(async move |this, cx| {
            // your login's part of .raylith (an older daemon still running has one for all)
            let kept = rpc.call("info", serde_json::json!({})).await.ok().and_then(|v| v["kept"].as_str().map(String::from));
            let mut failed = None;
            for (i, it) in items.iter().enumerate() {
                let name = base(&it.remote).to_string();
                // progress only: a closed pane just stops showing it
                let _ = this.update(cx, |this, cx| {
                    this.uploading = Some(format!("Uploading {} of {total}: {name}", i + 1));
                    cx.notify();
                });
                if let Err(e) = send_one(&rpc, it).await {
                    failed = Some(e);
                    break;
                }
            }
            let _ = this.update(cx, |this, cx| {
                this.uploads_going -= 1;
                if this.uploads_going == 0 {
                    this.uploading = None;
                }
                match failed {
                    Some(e) => this.error(format!("Upload stopped: {e}")),
                    None => {
                        let kept = kept.unwrap_or_else(|| format!("{}/.raylith", this.root.trim_end_matches('/')));
                        this.uploads.extend(names.iter().map(|n| format!("{kept}/{}", n.trim_start_matches(".raylith/"))));
                    }
                }
                this.note_draft(cx);
                cx.notify();
            });
        }));
    }

    /// A file or folder that's on the host already, by its whole path.
    pub fn attach_on_host(&mut self, path: String, cx: &mut Context<Self>) {
        if !self.uploads.contains(&path) {
            self.uploads.push(path);
            self.note_draft(cx);
        }
        cx.notify();
    }

    /// The uploaded files, for the message being sent: how the agent is told, and their names.
    pub(crate) fn take_uploads(&mut self) -> Option<(String, Vec<String>)> {
        if self.uploads.is_empty() {
            return None;
        }
        let list = self.uploads.iter().map(|p| format!("- {p}")).collect::<Vec<_>>().join("\n");
        let names = self.uploads.drain(..).map(|p| base(&p).to_string()).collect();
        Some((format!("<ide_attached_files>The user attached these files to this message. Read them:\n{list}</ide_attached_files>"), names))
    }

    /// What's attached (for tests).
    #[cfg(test)]
    pub fn attached_names(&self) -> Vec<String> {
        self.images.iter().map(|a| a.name.clone()).chain(self.uploads.iter().map(|p| base(p).to_string())).collect()
    }

    pub(super) fn attach_button(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        buttons::other("attach", cx)
            .debug_selector(|| "attach".into())
            .icon(crate::icons::extra(gpui_kit::assets::IconName::Paperclip))
            .label("Attach")
            .tooltip("Attach files from this computer")
            .on_click(cx.listener(|this, _, window, cx| this.pick_files(window, cx)))
    }

    /// A chip for each thing attached, as the explorer's selection has.
    pub(super) fn attached_chips(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out = Vec::new();
        for (k, (label, body)) in self.snippets.iter().enumerate() {
            out.push(Self::chip(Kind::Snippet, k, label.clone(), body.chars().take(500).collect(), cx));
        }
        for (k, a) in self.images.iter().enumerate() {
            out.push(Self::chip(Kind::Image, k, a.name.clone(), format!("{} goes with your message.", a.name), cx));
        }
        for (k, p) in self.uploads.iter().enumerate() {
            out.push(Self::chip(Kind::Upload, k, base(p).to_string(), format!("{} goes with your message.\n\nOn the host: {p}", base(p)), cx));
        }
        out
    }

    fn chip(kind: Kind, k: usize, name: String, tip: String, cx: &mut Context<Self>) -> AnyElement {
        let (id, what) = match kind {
            Kind::Snippet => ("snippet", "snippet"),
            Kind::Image => ("image", "attached"),
            Kind::Upload => ("upload", "attached"),
        };
        let tip: SharedString = tip.into();
        h_flex()
            .id((id, k))
            .debug_selector(move || format!("chip-{id}-{k}"))
            .gap_1p5()
            .px_2()
            .py_0p5()
            .round_sm()
            .text_xs()
            .bg(hex(theme::WHITE))
            .border_1()
            .border_color(hex(theme::accent()))
            .text_color(hex(theme::INK))
            .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx))
            .child(div().font_weight(FontWeight::SEMIBOLD).text_color(hex(theme::accent_strong())).child(what))
            .child(name)
            .child(
                div()
                    .id(("chip-x", k))
                    .debug_selector(move || format!("chip-{id}-{k}-x"))
                    .px_0p5()
                    .cursor_pointer()
                    .text_color(hex(theme::SIDEBAR))
                    .hover(|s| s.text_color(hex(theme::DANGER)))
                    .child("×")
                    .on_click(cx.listener(move |this, _, _, cx| this.detach_one(kind, k, cx))),
            )
            .into_any_element()
    }

    /// A chip's ×.
    fn detach_one(&mut self, kind: Kind, k: usize, cx: &mut Context<Self>) {
        // it may have gone with a message since it was drawn
        match kind {
            Kind::Snippet if k < self.snippets.len() => drop(self.snippets.remove(k)),
            Kind::Image if k < self.images.len() => drop(self.images.remove(k)),
            Kind::Upload if k < self.uploads.len() => drop(self.uploads.remove(k)),
            _ => {}
        }
        self.note_draft(cx);
        cx.notify();
    }
}

/// The last name in a path.
fn base(p: &str) -> &str {
    p.rsplit('/').next().unwrap_or(p)
}

/// Sends one attachment, chunk by chunk (each upload is a new file: no replacing to ask about).
async fn send_one(rpc: &Rpc, it: &crate::upload::Item) -> Result<(), String> {
    let mut file = crate::upload::Sending::open(it, true).await?;
    while file.step(rpc).await?.is_some() {}
    Ok(())
}
