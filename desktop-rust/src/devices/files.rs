use super::{Modules, storage};
use crate::store::Store;
use anyhow::{Context, Result, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use chrono::Utc;
use rusqlite::params;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs::{self, File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

pub(super) const CAP: u64 = 25 * 1024 * 1024;
pub(super) const BUNDLE: &str = "dingdong.resource-bundle.v1";
const CHUNK: usize = 32 * 1024;
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct Transfer {
    // Derived from Job::item on load. Do not infer this from a user-supplied filename.
    #[serde(skip)]
    pub bundle: bool,
    pub peer: String,
    pub id: String,
    pub device: String,
    pub name: String,
    pub sending: bool,
    pub size: u64,
    pub bytes: u64,
    #[serde(skip)]
    pub bytes_per_second: u64,
    pub state: String,
    pub error: String,
    pub lan: bool,
    pub version: u8,
    pub time: i64,
}
impl Transfer {
    pub(crate) fn visible(&self, modules: Modules) -> bool {
        if self.bundle {
            modules.library
        } else {
            modules.clipboard
        }
    }
    pub fn terminal(&self) -> bool {
        matches!(self.state.as_str(), "completed" | "sent" | "cancelled")
    }
}
#[derive(Clone, Serialize, Deserialize)]
struct Job {
    view: Transfer,
    path: PathBuf,
    fingerprint: String,
    item: Option<String>,
    #[serde(default)]
    last_digest: String,
    #[serde(default)]
    last_offset: u64,
    #[serde(skip)]
    sample: Option<(Instant, u64)>,
}
fn enabled(modules: Modules, item: Option<&str>) -> bool {
    if item == Some(BUNDLE) {
        modules.library
    } else {
        modules.clipboard
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    Offer,
    Chunk,
    Finish,
}
struct Pending {
    request: String,
    step: Step,
    offset: u64,
    deadline: Instant,
}
pub(super) struct Frame {
    pub peer: String,
    pub value: Value,
}
pub(super) struct Route<'a> {
    pub peer: &'a str,
    pub device: &'a str,
    pub version: u8,
    pub lan: bool,
}
pub(super) struct Files {
    root: PathBuf,
    jobs: HashMap<(String, String, bool), Job>,
    pending: HashMap<(String, String), Pending>,
    sequence: u64,
    pub received: u64,
    pub delivered_file: Option<PathBuf>,
    pub bundles_received: u64,
}
fn key(peer: &str, id: &str, send: bool) -> (String, String, bool) {
    (peer.into(), id.into(), send)
}
fn tag(peer: &str, id: &str) -> String {
    format!(
        "{:x}",
        Sha256::digest(format!("{}:{peer}{id}", peer.len()).as_bytes())
    )
}
fn safe_name(value: &str) -> String {
    let base = value.rsplit(['/', '\\']).next().unwrap_or("");
    let mut name = String::new();
    for c in base.chars() {
        if name.len() + c.len_utf8() > 160 {
            break;
        }
        name.push(if c.is_control() || "<>:\"|?*".contains(c) {
            '_'
        } else {
            c
        });
    }
    let clean = name.trim_end_matches([' ', '.']);
    let stem = clean.split('.').next().unwrap_or("").to_ascii_uppercase();
    if clean.is_empty()
        || matches!(
            stem.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        )
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.as_bytes()[3].is_ascii_digit())
    {
        format!("shared-{}", if clean.is_empty() { "file" } else { clean })
    } else {
        clean.into()
    }
}
fn fingerprint(path: &Path) -> Result<(u64, String)> {
    let stat = path.metadata()?;
    ensure!(stat.is_file(), "文件不可用");
    let at = stat
        .modified()?
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_micros();
    Ok((stat.len(), format!("{}:{at}", stat.len())))
}
fn file_frame(peer: &str, v: Value) -> Frame {
    Frame {
        peer: peer.into(),
        value: v,
    }
}
fn progress(store: &Store, job: &Job) -> Result<()> {
    store.db.execute("INSERT INTO device_file_jobs(peer,id,sending,data,stamp,terminal) VALUES(?1,?2,?3,?4,?5,?6)
        ON CONFLICT(peer,id,sending) DO UPDATE SET data=excluded.data,stamp=excluded.stamp,terminal=excluded.terminal",
        params![job.view.peer,job.view.id,job.view.sending,serde_json::to_string(job)?,job.view.time,job.view.terminal() || job.view.state=="failed"])?;
    Ok(())
}
fn update(store: &Store, job: &mut Job, state: &str, err: &str) -> Result<()> {
    if state == "active" {
        let now = Instant::now();
        let (at, offset) = *job.sample.get_or_insert((now, job.view.bytes));
        let elapsed = now.saturating_duration_since(at);
        if job.view.bytes < offset {
            job.view.bytes_per_second = 0;
            job.sample = Some((now, job.view.bytes));
        } else if elapsed >= Duration::from_millis(400) {
            let speed = (job.view.bytes - offset) as f64 / elapsed.as_secs_f64();
            job.view.bytes_per_second = if job.view.bytes_per_second == 0 {
                speed as u64
            } else {
                (job.view.bytes_per_second as f64 * 0.65 + speed * 0.35) as u64
            };
            job.sample = Some((now, job.view.bytes));
        }
    } else {
        job.view.bytes_per_second = 0;
        job.sample = None;
    }
    job.view.state = state.into();
    job.view.error = err.into();
    job.view.time = Utc::now().timestamp_millis();
    progress(store, job)?;
    if job.view.sending && job.view.terminal() && job.item.as_deref() == Some(BUNDLE) {
        crate::resource_transfer::sharing::discard_outbox(&store.dir, &job.path);
    }
    Ok(())
}
fn valid_id(id: &str, version: u8) -> bool {
    !id.is_empty()
        && id.len() <= if version == 1 { 160 } else { 128 }
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
}
impl Files {
    pub fn load(store: &Store) -> Result<Self> {
        let mut out = Self {
            root: store.dir.join("device-transfers"),
            jobs: HashMap::new(),
            pending: HashMap::new(),
            sequence: 0,
            received: 0,
            delivered_file: None,
            bundles_received: 0,
        };
        let mut sql = store
            .db
            .prepare("SELECT data FROM device_file_jobs ORDER BY stamp DESC")?;
        for raw in sql.query_map([], |r| r.get::<_, String>(0))? {
            let mut job: Job = serde_json::from_str(&raw?)?;
            job.view.bundle = job.item.as_deref() == Some(BUNDLE);
            if matches!(
                job.view.state.as_str(),
                "active" | "preparing" | "verifying"
            ) {
                let state = if job.view.version == 2 {
                    "waiting"
                } else {
                    "failed"
                };
                update(store, &mut job, state, "连接已中断")?;
                if job.view.version == 1 && !job.view.sending {
                    let _ = fs::remove_file(out.part(&job));
                }
            }
            out.jobs
                .insert(key(&job.view.peer, &job.view.id, job.view.sending), job);
        }
        out.trim(store)?;
        Ok(out)
    }
    fn trim(&mut self, store: &Store) -> Result<()> {
        let mut terminal: Vec<_> = self
            .jobs
            .iter()
            .filter(|(_, j)| j.view.terminal() || j.view.state == "failed")
            .map(|(k, j)| (j.view.time, k.clone()))
            .collect();
        if terminal.len() <= 100 {
            return Ok(());
        }
        terminal.sort_by(|a, b| b.cmp(a));
        for (_, k) in terminal.into_iter().skip(100) {
            store.db.execute(
                "DELETE FROM device_file_jobs WHERE peer=? AND id=? AND sending=?",
                params![k.0, k.1, k.2],
            )?;
            self.jobs.remove(&k);
        }
        Ok(())
    }
    fn part(&self, job: &Job) -> PathBuf {
        self.root
            .join(format!(".{}.part", tag(&job.view.peer, &job.view.id)))
    }
    fn output(&self, job: &Job) -> PathBuf {
        self.root
            .join(tag(&job.view.peer, &job.view.id))
            .join(&job.view.name)
    }
    pub fn views(&self) -> Vec<Transfer> {
        let mut list: Vec<_> = self.jobs.values().map(|j| j.view.clone()).collect();
        list.sort_by(|a, b| b.time.cmp(&a.time).then_with(|| a.id.cmp(&b.id)));
        list
    }
    pub fn start(
        &mut self,
        store: &Store,
        route: Route<'_>,
        path: PathBuf,
        item: Option<String>,
    ) -> Result<Frame> {
        let Route {
            peer,
            device,
            version,
            lan,
        } = route;
        let modules = Modules::read(&store.db)?;
        ensure!(enabled(modules, item.as_deref()), "item_unavailable");
        let (size, print) = fingerprint(&path)?;
        ensure!(
            size <= CAP || version == 2 && lan,
            "此连接的文件上限为 25 MiB，大文件需要双方处于已验证的本地网络"
        );
        ensure!(
            self.jobs
                .values()
                .filter(|j| j.view.visible(modules)
                    && j.view.sending
                    && !j.view.terminal()
                    && j.view.state != "failed")
                .count()
                < 3,
            "已有三项传输进行中"
        );
        self.trim(store)?;
        let id = store.new_id()?;
        let name = safe_name(
            path.file_name()
                .and_then(|n| n.to_str())
                .context("文件名无效")?,
        );
        let name = if item.as_deref() == Some(BUNDLE) {
            "dingdong-resources.json".into()
        } else {
            name
        };
        let job = Job {
            view: Transfer {
                bundle: item.as_deref() == Some(BUNDLE),
                peer: peer.into(),
                id: id.clone(),
                device: device.into(),
                name,
                sending: true,
                bytes_per_second: 0,
                size,
                bytes: 0,
                state: "preparing".into(),
                error: String::new(),
                lan,
                version,
                time: Utc::now().timestamp_millis(),
            },
            path,
            fingerprint: print,
            item,
            last_digest: String::new(),
            last_offset: 0,
            sample: None,
        };
        progress(store, &job)?;
        self.jobs.insert(key(peer, &id, true), job);
        self.next(store, peer, &id, Step::Offer, true)
    }
    fn next(
        &mut self,
        store: &Store,
        peer: &str,
        id: &str,
        step: Step,
        resume: bool,
    ) -> Result<Frame> {
        let job = self
            .jobs
            .get_mut(&key(peer, id, true))
            .context("传输已结束")?;
        ensure!(
            enabled(Modules::read(&store.db)?, job.item.as_deref()),
            "item_unavailable"
        );
        let view = &job.view;
        ensure!(fingerprint(&job.path)?.1 == job.fingerprint, "源文件已更改");
        let (v, offset) = match step {
            Step::Offer => (
                json!({"type":"transfer.offer","name":view.name,"size":view.size,"fingerprint":job.fingerprint,"itemId":job.item,"resume":resume}),
                view.bytes,
            ),
            Step::Chunk => {
                let mut file = File::open(&job.path)?;
                file.seek(SeekFrom::Start(view.bytes))?;
                let n = (view.size - view.bytes).min(CHUNK as u64) as usize;
                let mut bytes = vec![0; n];
                file.read_exact(&mut bytes)?;
                (
                    json!({"type":"transfer.chunk","offset":view.bytes,"digest":format!("{:x}",Sha256::digest(&bytes)),"data":STANDARD.encode(bytes)}),
                    view.bytes + n as u64,
                )
            }
            Step::Finish => (json!({"type":"transfer.finish"}), view.size),
        };
        let mut v = v;
        self.sequence += 1;
        let request = format!(
            "{}-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_micros(),
            self.sequence
        );
        if view.version == 2 {
            v["request"] = json!(request);
            v["id"] = json!(id);
            v["lanOnly"] = json!(view.size > CAP);
        } else {
            v["type"] = json!(match step {
                Step::Offer => "file.start",
                Step::Chunk => "file.chunk",
                Step::Finish => "file.end",
            });
            v["transferId"] = json!(id);
            if step == Step::Chunk {
                v["index"] = json!(view.bytes / (CHUNK as u64));
            }
        }
        self.pending.insert(
            (peer.into(), id.into()),
            Pending {
                request,
                step,
                offset,
                deadline: Instant::now() + Duration::from_secs(25),
            },
        );
        if step == Step::Finish {
            update(store, job, "verifying", "")?;
        }
        Ok(file_frame(peer, v))
    }
    fn ack(
        &mut self,
        store: &Store,
        peer: &str,
        id: &str,
        value: Option<&Value>,
    ) -> Result<Vec<Frame>> {
        let k = (peer.into(), id.into());
        let Some(p) = self.pending.get(&k) else {
            return Ok(vec![]);
        };
        if let Some(v) = value
            && v["request"] != p.request
        {
            return Ok(vec![]);
        }
        let p = self.pending.remove(&k).unwrap();
        let job = self
            .jobs
            .get_mut(&key(peer, id, true))
            .context("传输已移除")?;
        if let Some(err) = value.and_then(|v| v["error"].as_str()) {
            update(
                store,
                job,
                match err {
                    "paused" => "paused",
                    "waiting_lan" | "connection_lost" => "waiting",
                    _ => "failed",
                },
                err,
            )?;
            return Ok(vec![]);
        }
        if p.step == Step::Finish {
            ensure!(
                value.is_none_or(|v| v["done"] == true),
                "对端没有确认完整文件"
            );
            let state = if value.is_some() { "completed" } else { "sent" };
            update(store, job, state, "")?;
            return Ok(vec![]);
        }
        let offset = match value {
            None => p.offset,
            Some(v) => v["offset"].as_u64().context("对方传输位置无效")?,
        };
        ensure!(
            offset <= job.view.size
                && (offset == job.view.size || offset % CHUNK as u64 == 0)
                && (p.step == Step::Offer || offset == p.offset),
            "对方传输位置无效"
        );
        job.view.bytes = offset;
        update(store, job, "active", "")?;
        let step = if offset == job.view.size {
            Step::Finish
        } else {
            Step::Chunk
        };
        Ok(vec![self.next(store, peer, id, step, false)?])
    }
    pub fn written(&mut self, store: &Store, peer: &str, frame: &Value) -> Result<Vec<Frame>> {
        if !matches!(
            frame["type"].as_str(),
            Some("file.start" | "file.chunk" | "file.end")
        ) {
            return Ok(vec![]);
        }
        let Some(id) = frame["transferId"].as_str() else {
            return Ok(vec![]);
        };
        self.ack(store, peer, id, None)
    }
    /// Recheck the current authenticated route when a saved transfer resumes on a new socket.
    pub fn can_send(&mut self, store: &Store, frame: &Frame, verified_lan: bool) -> Result<bool> {
        let id = match frame.value["type"].as_str() {
            Some("transfer.offer" | "transfer.chunk" | "transfer.finish") => &frame.value["id"],
            Some("file.start" | "file.chunk" | "file.end") => &frame.value["transferId"],
            _ => return Ok(true),
        };
        let Some(id) = id.as_str() else {
            return Ok(false);
        };
        let Some(job) = self.jobs.get_mut(&key(&frame.peer, id, true)) else {
            return Ok(false);
        };
        if !enabled(Modules::read(&store.db)?, job.item.as_deref())
            || job.view.terminal()
            || job.view.state == "paused"
        {
            return Ok(false);
        }
        if verified_lan || job.view.size <= CAP {
            return Ok(true);
        }
        self.pending.remove(&(frame.peer.clone(), id.into()));
        job.view.lan = false;
        update(store, job, "waiting", "waiting_lan")?;
        Ok(false)
    }
    pub fn handle(
        &mut self,
        store: &Store,
        peer: &str,
        name: &str,
        lan: bool,
        v: &Value,
    ) -> Result<Vec<Frame>> {
        let typ = v["type"].as_str().unwrap_or("");
        let version = if typ.starts_with("transfer.") { 2 } else { 1 };
        let Some(id) = v[if version == 1 { "transferId" } else { "id" }]
            .as_str()
            .filter(|s| valid_id(s, version))
        else {
            return Ok(vec![]);
        };
        if typ == "transfer.reply" {
            let result = self.ack(store, peer, id, Some(v));
            if let Err(e) = &result
                && let Some(j) = self.jobs.get_mut(&key(peer, id, true))
            {
                update(store, j, "failed", &e.to_string())?;
            }
            return result;
        }
        if typ == "transfer.control" {
            return self.control(store, peer, id, v["action"].as_str().unwrap_or(""), true);
        }
        if version == 2
            && v["request"]
                .as_str()
                .is_none_or(|r| r.is_empty() || r.len() > 128)
        {
            return Ok(vec![]);
        }
        // Only an initial offer carries an item ID. Subsequent frames are
        // bound to the kind recorded in the authenticated peer's transfer.
        let item = if matches!(typ, "transfer.offer" | "file.start") {
            v["itemId"].as_str()
        } else {
            self.jobs
                .get(&key(peer, id, false))
                .and_then(|job| job.item.as_deref())
        };
        if !enabled(Modules::read(&store.db)?, item) {
            return Ok(if version == 2 {
                vec![file_frame(
                    peer,
                    json!({"type":"transfer.reply","id":id,"request":v["request"],"error":"item_unavailable"}),
                )]
            } else {
                vec![]
            });
        }
        if !lan
            && matches!(typ, "transfer.chunk" | "transfer.finish")
            && let Some(job) = self.jobs.get_mut(&key(peer, id, false))
            && !job.view.terminal()
            && job.view.size > CAP
        {
            job.view.lan = false;
            update(store, job, "waiting", "waiting_lan")?;
            return Ok(vec![file_frame(
                peer,
                json!({"type":"transfer.reply","id":id,"request":v["request"],"error":"waiting_lan"}),
            )]);
        }
        let result = match typ {
            "transfer.offer" | "file.start" => self.offer(
                store,
                Route {
                    peer,
                    device: name,
                    version,
                    lan,
                },
                id,
                v,
            ),
            "transfer.chunk" | "file.chunk" => self.chunk(store, peer, id, version, v),
            "transfer.finish" | "file.end" => self.finish(store, peer, id),
            _ => return Ok(vec![]),
        };
        let mut fields = match result {
            Ok(fields) => fields,
            Err(e) => {
                if let Some(j) = self.jobs.get_mut(&key(peer, id, false))
                    && !j.view.terminal()
                    && j.view.state != "paused"
                {
                    update(store, j, "failed", &e.to_string())?;
                    if version == 1 {
                        let _ = fs::remove_file(self.part(&self.jobs[&key(peer, id, false)]));
                    }
                }
                if version == 1 {
                    return Err(e);
                }
                json!({"error":e.to_string()})
            }
        };
        if version == 1 {
            return Ok(vec![]);
        }
        fields["type"] = json!("transfer.reply");
        fields["id"] = json!(id);
        fields["request"] = v["request"].clone();
        Ok(vec![file_frame(peer, fields)])
    }
    fn offer(&mut self, store: &Store, route: Route<'_>, id: &str, v: &Value) -> Result<Value> {
        let Route {
            peer,
            device,
            version,
            lan,
        } = route;
        let size = v["size"]
            .as_u64()
            .filter(|s| *s <= 9_007_199_254_740_991)
            .context("invalid_metadata")?;
        let name = v["name"]
            .as_str()
            .filter(|s| !s.is_empty() && s.len() <= 2048)
            .context("invalid_metadata")?;
        ensure!(size <= CAP || version == 2 && lan, "waiting_lan");
        let fingerprint = if version == 1 {
            String::new()
        } else {
            v["fingerprint"]
                .as_str()
                .filter(|s| s.len() <= 256)
                .context("invalid_metadata")?
                .into()
        };
        let k = key(peer, id, false);
        ensure!(
            !self.jobs.contains_key(&key(peer, id, true)),
            "source_changed"
        );
        if v["itemId"] == BUNDLE {
            ensure!(
                version == 2
                    && size <= CAP
                    && store.db.query_row(
                        "SELECT EXISTS(SELECT 1 FROM computer_devices WHERE id=? AND paused=0)",
                        [peer],
                        |r| r.get::<_, bool>(0)
                    )?,
                "item_unavailable"
            );
        }
        if let Some(j) = self.jobs.get_mut(&k) {
            ensure!(
                j.fingerprint == fingerprint
                    && j.view.name == safe_name(name)
                    && j.view.size == size
                    && (j.item.as_deref() == Some(BUNDLE)) == (v["itemId"] == BUNDLE),
                "source_changed"
            );
            ensure!(j.view.state != "cancelled", "cancelled");
            if j.view.state == "completed" {
                return Ok(json!({"offset":size}));
            }
            ensure!(j.view.state != "paused" || v["resume"] == true, "paused");
        } else {
            let modules = Modules::read(&store.db)?;
            ensure!(
                self.jobs
                    .values()
                    .filter(|j| j.view.visible(modules)
                        && !j.view.sending
                        && !j.view.terminal()
                        && j.view.state != "failed")
                    .count()
                    < 3,
                "too_many_transfers"
            );
            self.trim(store)?;
            self.jobs.insert(
                k.clone(),
                Job {
                    view: Transfer {
                        bundle: v["itemId"] == BUNDLE,
                        peer: peer.into(),
                        id: id.into(),
                        device: device.into(),
                        name: safe_name(name),
                        sending: false,
                        bytes_per_second: 0,
                        size,
                        bytes: 0,
                        state: "preparing".into(),
                        error: String::new(),
                        lan,
                        version,
                        time: Utc::now().timestamp_millis(),
                    },
                    path: PathBuf::new(),
                    fingerprint,
                    item: (v["itemId"] == BUNDLE).then(|| BUNDLE.to_owned()),
                    last_digest: String::new(),
                    last_offset: 0,
                    sample: None,
                },
            );
        }
        let path = self.part(&self.jobs[&k]);
        fs::create_dir_all(&self.root)?;
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(path)?;
        let j = self.jobs.get_mut(&k).unwrap();
        let mut offset = if version == 2 {
            file.metadata()?.len().min(j.view.bytes)
        } else {
            0
        };
        if offset > size {
            offset = 0
        }
        if offset != size {
            offset -= offset % CHUNK as u64;
        }
        file.set_len(offset)?;
        j.view.bytes = offset;
        j.view.lan = lan;
        update(store, j, "active", "")?;
        Ok(json!({"offset":offset}))
    }
    fn chunk(
        &mut self,
        store: &Store,
        peer: &str,
        id: &str,
        protocol: u8,
        v: &Value,
    ) -> Result<Value> {
        let k = key(peer, id, false);
        let part = self.part(self.jobs.get(&k).context("restart_required")?);
        let job = self.jobs.get_mut(&k).unwrap();
        ensure!(
            job.view.state == "active" && job.view.version == protocol,
            "paused"
        );
        let offset = if protocol == 2 {
            v["offset"].as_u64()
        } else {
            v["index"]
                .as_u64()
                .and_then(|n| n.checked_mul(CHUNK as u64))
        }
        .context("invalid_offset")?;
        let encoded = v["data"]
            .as_str()
            .filter(|s| s.len() <= CHUNK.div_ceil(3) * 4)
            .context("invalid_chunk")?;
        let bytes = STANDARD.decode(encoded).context("invalid_chunk")?;
        let next = offset
            .checked_add(bytes.len() as u64)
            .context("invalid_offset")?;
        ensure!(
            !bytes.is_empty() && bytes.len() <= CHUNK && next <= job.view.size,
            "invalid_chunk"
        );
        let digest = format!("{:x}", Sha256::digest(&bytes));
        if protocol == 2 {
            ensure!(v["digest"] == digest, "checksum_failed");
        }
        if offset == job.view.bytes {
            let mut file = OpenOptions::new().write(true).open(part)?;
            file.seek(SeekFrom::Start(offset))?;
            file.write_all(&bytes)?;
            job.view.bytes = next;
            job.last_digest = digest;
            job.last_offset = offset;
            update(store, job, "active", "")?;
        } else {
            ensure!(
                protocol == 2
                    && job.last_offset == offset
                    && digest == job.last_digest
                    && next == job.view.bytes,
                "invalid_offset"
            );
        }
        Ok(json!({"offset":job.view.bytes}))
    }
    fn finish(&mut self, store: &Store, peer: &str, id: &str) -> Result<Value> {
        let k = key(peer, id, false);
        let job = self.jobs.get(&k).context("restart_required")?;
        if job.view.state == "completed" {
            return Ok(json!({"done":true}));
        }
        ensure!(
            job.view.state == "active" && job.view.bytes == job.view.size,
            "incomplete"
        );
        ensure!(
            enabled(Modules::read(&store.db)?, job.item.as_deref()),
            "item_unavailable"
        );
        let bundle = job.item.as_deref() == Some(BUNDLE);
        if bundle {
            ensure!(
                job.view.size <= CAP
                    && store.db.query_row(
                        "SELECT EXISTS(SELECT 1 FROM computer_devices WHERE id=? AND paused=0)",
                        [peer],
                        |r| r.get::<_, bool>(0)
                    )?,
                "item_unavailable"
            );
        }
        let part = self.part(job);
        let output = self.output(job);
        fs::create_dir_all(output.parent().context("storage_error")?)?;
        if part.is_file() {
            ensure!(part.metadata()?.len() == job.view.size, "incomplete");
            ensure!(!output.exists(), "storage_error");
            fs::rename(&part, &output)?;
        }
        ensure!(output.metadata()?.len() == job.view.size, "incomplete");
        if bundle {
            crate::resource_transfer::inbox::receive(store, peer, &job.view.device, id, &output)?;
            self.bundles_received = self.bundles_received.wrapping_add(1);
        } else if storage::receive_file(store, &job.view, &output)? {
            self.received = self.received.wrapping_add(1);
            self.delivered_file = Some(output.clone());
        }
        update(store, self.jobs.get_mut(&k).unwrap(), "completed", "")?;
        if bundle {
            let _ = fs::remove_file(output);
        }
        Ok(json!({"done":true}))
    }
    pub fn control(
        &mut self,
        store: &Store,
        peer: &str,
        id: &str,
        action: &str,
        remote: bool,
    ) -> Result<Vec<Frame>> {
        let sending = self.jobs.contains_key(&key(peer, id, true));
        let k = key(peer, id, sending);
        let Some(job) = self.jobs.get(&k) else {
            return Ok(vec![]);
        };
        if job.view.terminal() {
            return Ok(vec![]);
        }
        if action == "resume" && !enabled(Modules::read(&store.db)?, job.item.as_deref()) {
            return Ok(vec![]);
        }
        let part = self.part(job);
        let protocol = job.view.version;
        if action != "cancel" && protocol == 1 {
            return Ok(vec![]);
        }
        let status = match action {
            "cancel" => "cancelled",
            "pause" => "paused",
            "resume" => "waiting",
            _ => return Ok(vec![]),
        };
        self.pending.remove(&(peer.into(), id.into()));
        update(store, self.jobs.get_mut(&k).unwrap(), status, "")?;
        if !sending && action == "cancel" {
            let _ = fs::remove_file(part);
        }
        if sending && action == "resume" {
            return Ok(vec![self.next(store, peer, id, Step::Offer, true)?]);
        }
        Ok(if !remote && protocol == 2 {
            vec![file_frame(
                peer,
                json!({"type":"transfer.control","id":id,"action":action}),
            )]
        } else {
            vec![]
        })
    }
    pub fn disconnect(&mut self, store: &Store, peer: &str, forget: bool) -> Result<()> {
        self.pending.retain(|(p, _), _| p != peer);
        let keys: Vec<_> = self
            .jobs
            .iter()
            .filter(|(_, j)| j.view.peer == peer && !j.view.terminal() && j.view.state != "failed")
            .map(|(k, _)| k.clone())
            .collect();
        for k in keys {
            let j = &self.jobs[&k];
            let part = self.part(j);
            let state = if forget {
                "cancelled"
            } else if j.view.version == 1 {
                "failed"
            } else if j.view.state == "paused" {
                "paused"
            } else {
                "waiting"
            };
            if !j.view.sending && (forget || j.view.version == 1) {
                let _ = fs::remove_file(part);
            }
            update(store, self.jobs.get_mut(&k).unwrap(), state, "连接已断开")?;
        }
        Ok(())
    }
    pub fn pause_disabled(
        &mut self,
        store: &Store,
        modules: Modules,
        queued: &mut std::collections::VecDeque<Frame>,
    ) -> Result<()> {
        let blocked: Vec<_> = self
            .jobs
            .values()
            .filter(|j| {
                !enabled(modules, j.item.as_deref())
                    && !j.view.terminal()
                    && !matches!(j.view.state.as_str(), "paused" | "failed")
            })
            .map(|j| (j.view.peer.clone(), j.view.id.clone(), j.view.version))
            .collect();
        for (peer, id, version) in blocked {
            queued.retain(|frame| {
                frame.peer != peer || (frame.value["id"] != id && frame.value["transferId"] != id)
            });
            // V2 is resumable. V1 can only cancel the unfinished transfer.
            let action = if version == 2 && Modules::explicit(&store.db)? {
                "pause"
            } else {
                "cancel"
            };
            queued.extend(self.control(store, &peer, &id, action, false)?);
        }
        Ok(())
    }
    pub fn retry(&mut self, store: &Store, peer: &str) -> Result<Vec<Frame>> {
        let modules = Modules::read(&store.db)?;
        let ids: Vec<_> = self
            .jobs
            .values()
            .filter(|j| {
                j.view.peer == peer
                    && enabled(modules, j.item.as_deref())
                    && j.view.sending
                    && j.view.state == "waiting"
                    && j.view.version == 2
            })
            .map(|j| j.view.id.clone())
            .collect();
        ids.into_iter()
            .map(|id| self.next(store, peer, &id, Step::Offer, false))
            .collect()
    }
    pub fn tick(&mut self, store: &Store) -> Result<bool> {
        let expired: Vec<_> = self
            .pending
            .iter()
            .filter(|(_, p)| p.deadline <= Instant::now())
            .map(|(k, _)| k.clone())
            .collect();
        let changed = !expired.is_empty();
        for (p, i) in expired {
            self.pending.remove(&(p.clone(), i.clone()));
            if let Some(j) = self.jobs.get_mut(&key(&p, &i, true)) {
                update(store, j, "waiting", "等待对端确认超时")?;
            }
        }
        Ok(changed)
    }
    pub fn clear_history(&mut self, store: &Store) -> Result<()> {
        let tx = rusqlite::Transaction::new_unchecked(
            &store.db,
            rusqlite::TransactionBehavior::Immediate,
        )?;
        let modules = Modules::read(&tx)?;
        tx.execute(
            "DELETE FROM device_file_jobs WHERE terminal=1 AND
             CASE WHEN json_extract(data,'$.item')=?1 THEN ?2 ELSE ?3 END",
            params![BUNDLE, modules.library, modules.clipboard],
        )?;
        tx.commit()?;
        self.jobs.retain(|_, j| {
            !j.view.visible(modules) || (!j.view.terminal() && j.view.state != "failed")
        });
        Ok(())
    }
}
