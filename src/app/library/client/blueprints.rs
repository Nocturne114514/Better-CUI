//! 全局蓝图只读，用户蓝图位于当前 Comfy-User 的 subgraphs 目录。
//! 服务返回的路径只作为 URL 单个参数，绝不解释为本机路径或外部网址。
use super::*;

const MAX_ITEM: u64 = 16 << 20;
const MAX_TOTAL: usize = 128 << 20;

pub(in crate::app) struct Source {
    pub key: String,
    pub name: String,
    pub info: V,
    pub doc: V,
    pub user: bool,
}

#[derive(Default)]
pub(in crate::app) struct Listing {
    pub items: Vec<Source>,
    pub errors: Vec<String>,
    bytes: usize,
}

impl Listing {
    fn add(&mut self, item: Result<Source>) -> Result<()> {
        match item {
            Ok(source) => {
                self.bytes += serde_json::to_vec(&source.doc)?.len();
                ensure!(self.bytes <= MAX_TOTAL, "蓝图总量超过 128 MiB");
                self.items.push(source);
            }
            Err(e) => self.errors.push(e.to_string()),
        }
        Ok(())
    }
}

fn url(base: &str, name: &str) -> Result<String> {
    ensure!(
        crate::valid_server(base) && valid(name),
        "蓝图地址或文件名无效"
    );
    let mut url = url::Url::parse(base)?;
    url.path_segments_mut()
        .map_err(|_| anyhow::anyhow!("无效服务地址"))?
        .pop_if_empty()
        .push("userdata")
        .push(&format!("subgraphs/{name}"));
    Ok(url.into())
}

fn get(agent: &Agent, profile: &Profile, endpoint: &str) -> Result<V> {
    let mut r = profile.scope(agent.get(endpoint)).call()?;
    ensure!(r.status().is_success(), "读取蓝图失败");
    let bytes = r.body_mut().with_config().limit(MAX_ITEM).read_to_vec()?;
    Ok(serde_json::from_slice(
        bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes),
    )?)
}

/// 当前桌面客户端对应原版 local 发行方式。旧服务可能直接内嵌 data，
/// 新版按 ID 单独提供 JSON 字符串。只沿用当前服务的固定子路径。
fn installed(agent: &Agent, base: &str, out: &mut Listing) -> Result<()> {
    let public = Profile::default();
    let index = get(agent, &public, &format!("{base}/global_subgraphs"))?;
    let rows = index.as_object().context("无效全局蓝图列表")?;
    ensure!(rows.len() <= 2048, "全局蓝图列表过大");
    for (id, row) in rows {
        let info = &row["info"];
        let dist = list(&info["includeOnDistributions"]);
        if !list(&info["requiresCustomNodes"]).is_empty()
            || (!dist.is_empty() && !dist.iter().any(|v| v == "local"))
        {
            continue;
        }
        out.add((|| {
            ensure!(
                !id.is_empty()
                    && id
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-')),
                "无效全局蓝图 ID"
            );
            let name = row["name"].as_str().context("全局蓝图缺少名称")?.to_owned();
            let loaded;
            let data = if let Some(raw) = row["data"].as_str() {
                raw
            } else {
                loaded = get(agent, &public, &format!("{base}/global_subgraphs/{id}"))?;
                loaded["data"].as_str().context("蓝图缺少 data")?
            };
            Ok(Source {
                key: id.clone(),
                name,
                info: info.clone(),
                doc: parse(data)?,
                user: false,
            })
        })())?;
    }
    Ok(())
}

fn personal(agent: &Agent, base: &str, profile: &Profile, out: &mut Listing) -> Result<()> {
    verify(agent, base, profile)?;
    let mut r = match profile
        .scope(agent.get(format!(
            "{base}/userdata?dir=subgraphs&recurse=true&full_info=true"
        )))
        .call()
    {
        Err(ureq::Error::StatusCode(404)) => return Ok(()),
        res => res?,
    };
    ensure!(r.status().is_success(), "读取用户蓝图列表失败");
    let index: V = r.body_mut().with_config().limit(MAX_ITEM).read_json()?;
    let rows = index.as_array().context("无效用户蓝图列表")?;
    ensure!(rows.len() <= 2048, "用户蓝图列表过大");
    for row in rows {
        let Some(path) = row["path"]
            .as_str()
            .or_else(|| row.as_str())
            .filter(|s| s.ends_with(".json") && valid(s))
        else {
            continue;
        };
        let name = path
            .rsplit('/')
            .next()
            .unwrap()
            .strip_suffix(".json")
            .unwrap()
            .to_owned();
        out.add((|| {
            let doc = crate::graph::validate(get(agent, profile, &url(base, path)?)?)?;
            Ok(Source {
                key: name.clone(),
                name,
                info: V::Null,
                doc,
                user: true,
            })
        })())?;
    }
    verify(agent, base, profile)?;
    Ok(())
}

/// 单个损坏的插件蓝图或未启用的用户目录，不应使其余内置蓝图消失。
pub(in crate::app) fn fetch(base: &str, profile: &Profile) -> Result<Listing> {
    ensure!(crate::valid_server(base), "请连接后端");
    let agent = client();
    let mut result = Listing::default();
    if let Err(e) = installed(&agent, base, &mut result) {
        result.errors.push(format!("全局蓝图 · {e}"));
    }
    let public = result.items.len();
    if let Err(e) = personal(&agent, base, profile, &mut result) {
        result.items.truncate(public);
        result.errors.push(format!("用户蓝图 · {e}"));
    }
    Ok(result)
}

/// 只在明确点击保存后创建文件。由后端检查重名，回读成功才更新侧栏。
pub(in crate::app) fn publish(base: &str, profile: &Profile, name: &str, doc: &V) -> Result<()> {
    ensure!(
        !name.trim().is_empty() && !name.contains('/'),
        "请输入不含斜杠的蓝图名称"
    );
    let file = format!("{name}.json");
    let endpoint = url(base, &file)?;
    let data = serde_json::to_vec(doc)?;
    ensure!(data.len() as u64 <= MAX_ITEM, "蓝图超过 16 MiB");
    let agent = client();
    verify(&agent, base, profile)?;
    let result = profile
        .scope(agent.post(format!("{endpoint}?overwrite=false&full_info=true")))
        .content_type("application/json")
        .send(data.as_slice());
    let response = match result {
        Err(ureq::Error::StatusCode(409)) => bail!("已存在同名蓝图，请换一个名称"),
        res => res?,
    };
    ensure!(
        response.status().is_success() && get(&agent, profile, &endpoint)? == *doc,
        "无法确认蓝图保存结果，请刷新"
    );
    Ok(())
}
