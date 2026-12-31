//! 子图转换过程中，旧的边被删除，新边按端点顺序分配编号。这里用旧边 ID
//! 读取原始路径，新边 ID 记录结果。最终统一写回两端，避免在半成品上解析反向引用。
use super::*;

#[derive(Clone, Default)]
pub(crate) struct Routing {
    points: Vec<V>,
    paths: HashMap<String, Vec<u64>>,
    floating: Vec<floating::Floating>,
}

/// 只记录实例上已有悬空线的槽，避免为其余端口复制整条路径。
/// 输入槽和输出槽独立编号。尚未匹配到固定端时保留空表，不能默默丢弃线头。
pub(crate) struct InstanceEnds {
    ports: HashMap<(bool, usize), Vec<Anchor>>,
}

struct Anchor {
    end: Endpoint,
    prefix: Vec<u64>,
}

impl InstanceEnds {
    /// 子图边按数据流排列，悬空路径则从固定端出发，输入侧需要反转。
    /// 按内部连线顺序记录所有输入目标。输出仍只允许有一个来源。
    pub fn bind(&mut self, out: bool, slot: usize, end: Endpoint, path: &[u64]) -> Result<()> {
        if let Some(entry) = self.ports.get_mut(&(out, slot)) {
            ensure!(!out || entry.is_empty(), "子图输出有多条上游连线");
            ensure!(end.0.is_some(), "悬空线无法固定到虚拟边界");
            let mut prefix = path.to_vec();
            if !out {
                prefix.reverse();
            }
            entry.push(Anchor { end, prefix });
        }
        Ok(())
    }
}

/// 固定端不同的悬空线不能共用点。复制时按分支缓存新号，使同一固定端下
/// 的多条线仍共享原来的路径。原始点 ID 已经由 import 统一到父图编号空间。
struct BranchPoints {
    last: u64,
    originals: HashMap<u64, usize>,
    copies: HashMap<(usize, u64), u64>,
    occupied: HashMap<(i32, i32), i32>,
    /// 展开后的节点和子图边界，按上边缘排序，已计入线头及手柄热区。
    obstacles: Vec<egui::Rect>,
}

impl BranchPoints {
    fn new(doc: &V, parent: &V, points: &[V]) -> Result<Self> {
        use crate::route_view::{POINT_RADIUS, SLOT_OFFSET, SLOT_RADIUS};
        // 仅一拖多时构建。parent 已经移除实例并插入内部节点，不能拿展开前的
        // 实例外框避让。折叠标题和边界卡片沿用画布尺寸，透明分组不占用区域。
        let margin = Vec2::new(SLOT_OFFSET + 2. * SLOT_RADIUS + 2., POINT_RADIUS + 2.);
        let mut obstacles: Vec<_> = list(&parent["nodes"])
            .iter()
            .map(crate::canvas::bounds)
            .chain(
                ["inputNode", "outputNode"]
                    .into_iter()
                    .filter_map(|k| crate::canvas::boundary_rect(parent, k)),
            )
            .map(|r| r.expand2(margin))
            .collect();
        ensure!(
            obstacles.iter().all(egui::Rect::is_finite),
            "节点坐标超出范围"
        );
        obstacles.sort_by(|a, b| a.top().total_cmp(&b.top()));
        let mut last = next_id(doc)? - 1;
        let mut originals = HashMap::new();
        let mut occupied = HashMap::new();
        for (i, point) in points.iter().enumerate() {
            let id = positive(&point["id"])?;
            last = last.max(id);
            originals.insert(id, i);
            let (x, y) = Self::cell(&point["pos"]);
            occupied.insert((x, y), y + 1);
        }
        Ok(Self {
            last,
            originals,
            copies: HashMap::new(),
            occupied,
            obstacles,
        })
    }

    fn cell(pos: &V) -> (i32, i32) {
        let [x, y] = pair(pos);
        ((x / 32.).round() as i32, (y / 32.).round() as i32)
    }

    /// 只错开新线头，保留其余拐点的世界坐标。连续分支跳过已用区间，
    /// 以免数百条线从同一点出发时反复从第一行找空位。
    fn copy(&mut self, points: &mut Vec<V>, branch: usize, old: u64) -> Result<u64> {
        if let Some(&id) = self.copies.get(&(branch, old)) {
            return Ok(id);
        }
        let mut p = points[*self.originals.get(&old).context("缺少分支原始点")?].clone();
        self.last = self.last.checked_add(1).context("分线点编号耗尽")?;
        p["id"] = json!(self.last);
        if !p["floating"].is_null() {
            let (x, y) = Self::cell(&p["pos"]);
            let pos = Pos2::from(pair(&p["pos"]));
            let available = |mut row| {
                while let Some(&next) = self.occupied.get(&(x, row)) {
                    row = next;
                }
                row
            };
            let mut row = available(y + 1);
            let candidate = |row: i32| pos.y + (row - y) as f32 * 32.;
            // 一次跨过整块遮挡区，再跳过已占网格。按顶边有序扫描，候选行
            // 只会增加，已跨过的节点不会重新遮挡。巨大节点也不必逐行尝试。
            for rect in &self.obstacles {
                let current = candidate(row);
                if rect.top() > current {
                    break;
                }
                if rect.contains(Pos2::new(pos.x, current)) {
                    ensure!(rect.bottom() < 1e8, "没有可用的悬空线头位置");
                    let steps =
                        ((f64::from(rect.bottom()) - f64::from(pos.y)) / 32.).floor() as i32 + 1;
                    row = available(y + steps);
                    // 大坐标的 f32 舍入可能让刚跨过的下一行仍落在边界上。
                    if candidate(row) <= rect.bottom() {
                        row = available(row + 1);
                    }
                }
            }
            self.occupied.insert((x, y + 1), row + 1);
            self.occupied.insert((x, row), row + 1);
            p["pos"] = position(Pos2::new(pos.x, candidate(row)))?;
        }
        points.push(p);
        self.copies.insert((branch, old), self.last);
        Ok(self.last)
    }
}

impl Routing {
    pub fn read(g: &V) -> Result<Self> {
        let routes = Routes::read(g)?;
        let paths = list(&g["links"])
            .iter()
            .zip(routes.paths)
            .map(|(l, p)| (key(slot(l, 0)), p))
            .collect::<HashMap<_, _>>();
        ensure!(paths.len() == list(&g["links"]).len(), "连线编号重复");
        Ok(Self {
            points: routes.points,
            floating: routes.floating,
            paths,
        })
    }

    /// 初始共享候选点表，write 时按实际引用裁去未使用的点。
    pub fn empty_copy(&self) -> Self {
        Self {
            points: self.points.clone(),
            floating: self.floating.clone(),
            paths: HashMap::new(),
        }
    }

    pub fn path(&self, l: &V) -> &[u64] {
        self.paths.get(&key(slot(l, 0))).map_or(&[], Vec::as_slice)
    }

    /// 仅在 wire 成功后调用。空路径也要覆盖旧索引，防止旧格式计数器重用 ID。
    pub fn track(&mut self, g: &V, path: &[u64]) -> Result<()> {
        let l = list(&g["links"]).last().context("找不到新增连线")?;
        self.paths.insert(key(slot(l, 0)), path.to_vec());
        Ok(())
    }

    pub fn commit(self, g: &mut V) -> Result<()> {
        if self.points.is_empty() {
            return Ok(());
        }
        let paths = list(&g["links"])
            .iter()
            .map(|l| self.path(l).to_vec())
            .collect();
        // 打包时悬空边整体跟随唯一固定端，子图和父图不能各留一份。
        let floating = self
            .floating
            .into_iter()
            .filter(|f| list(&g["nodes"]).iter().any(|n| &n["id"] == f.owner()))
            .collect();
        Routes {
            floating,
            points: self.points,
            paths,
        }
        .write(g)
    }

    /// 展开的点与节点共用平移量。即使当前实例是最后一个，也按全图分配新 ID，
    /// 确保另一个实例继续引用原定义时不会和父图共用同一组几何实体。
    pub fn import(&mut self, doc: &V, child: &mut Self, delta: Vec2) -> Result<()> {
        if child.points.is_empty() {
            return Ok(());
        }
        let first = next_id(doc)?;
        let mut ids = HashMap::new();
        for (i, mut p) in child.points.drain(..).enumerate() {
            let id = first.checked_add(i as u64).context("分线点编号耗尽")?;
            ids.insert(positive(&p["id"])?, id);
            p["id"] = json!(id);
            p["pos"] = position(Pos2::from(pair(&p["pos"])) + delta)?;
            self.points.push(p);
        }
        for path in child
            .paths
            .values_mut()
            .chain(child.floating.iter_mut().map(|f| &mut f.path))
        {
            for id in path {
                *id = ids[id];
            }
        }
        Ok(())
    }

    /// 展开子图时内部节点可能全部换号。内部悬空边必须指向新实例，并分配新的边号。
    pub fn import_floating(
        &mut self,
        parent: &mut V,
        child: &mut Self,
        nodes: &[V],
        indices: &[usize],
    ) -> Result<()> {
        for mut f in child.floating.drain(..) {
            let i = nodes
                .iter()
                .position(|n| &n["id"] == f.owner())
                .context("找不到悬空线的固定端")?;
            f.remap(parent, indices[i])?;
            self.floating.push(f);
        }
        Ok(())
    }

    pub fn instance_ends(&self, node: &V) -> Result<InstanceEnds> {
        let mut ports = HashMap::new();
        for f in self.floating.iter().filter(|f| f.owner() == node) {
            ports.insert(
                (f.out(), port(&f.link, if f.out() { 2 } else { 4 })?),
                Vec::new(),
            );
        }
        Ok(InstanceEnds { ports })
    }

    /// 第一条分支继承外部悬空边号和末点。其他目标获得自己的反向路径，
    /// 否则续接其中一条线会改变另一条线的 parentId 和固定端。
    pub fn reanchor(
        &mut self,
        doc: &V,
        parent: &mut V,
        node: &V,
        ends: InstanceEnds,
    ) -> Result<()> {
        if ends.ports.is_empty() {
            return Ok(());
        }
        let mut copies = None;
        let mut remaining = floating::MAX_PATH_ITEMS;
        for f in std::mem::take(&mut self.floating) {
            if f.owner() != node {
                remaining = remaining
                    .checked_sub(f.path.len())
                    .context("展开后悬空路径过长")?;
                self.floating.push(f);
                continue;
            }
            let out = f.out();
            let k = if out { 1 } else { 3 };
            let slot = port(&f.link, k + 1)?;
            let anchors = ends
                .ports
                .get(&(out, slot))
                .filter(|a| !a.is_empty())
                .context("悬空线端口缺少内部连接，请先接通或删除悬空线")?;
            for (branch, anchor) in anchors.iter().enumerate() {
                // 先扣除完整路径长度，再复制几何，防止小文档通过扇出放大内存占用。
                remaining = remaining
                    .checked_sub(anchor.prefix.len() + f.path.len())
                    .context("展开后悬空路径过长")?;
                let socket = endpoint_port(parent, anchor.end, out);
                ensure!(
                    socket.is_object() && compatible(text(&socket["type"]), text(&f.link["type"])),
                    "展开后的悬空线端口类型不匹配"
                );
                ensure!(
                    out || input_link(parent, anchor.end).is_null(),
                    "展开后的悬空输入已连接"
                );
                let mut link = f.link.clone();
                set_slot(&mut link, k, endpoint_id(parent, anchor.end, out).clone());
                set_slot(&mut link, k + 1, json!(anchor.end.1));
                link["type"] = socket["type"].clone();
                let mut path: Vec<_> = anchor.prefix.iter().chain(&f.path).copied().collect();
                if branch != 0 {
                    link["id"] = crate::graph::next_id(parent, false)?;
                    let copies = match &mut copies {
                        Some(c) => c,
                        None => copies.insert(BranchPoints::new(doc, parent, &self.points)?),
                    };
                    for id in &mut path {
                        *id = copies.copy(&mut self.points, branch, *id)?;
                    }
                }
                self.floating.push(floating::Floating { link, path });
            }
        }
        Ok(())
    }

    /// 每条跨界线只有一个切口。返回从源端开始留在源图层的点数。
    /// 同层连线的所有点优先归该层，即使它们也被一条跨界线使用。
    pub fn cuts(
        &self,
        g: &V,
        inside: &HashSet<String>,
        selected: &HashSet<u64>,
    ) -> Result<Vec<usize>> {
        let links = list(&g["links"]);
        let sides = |l: &V| {
            (
                inside.contains(&key(slot(l, 1))),
                inside.contains(&key(slot(l, 3))),
            )
        };
        let mut fixed = HashSet::<u64>::new();
        for f in &self.floating {
            fixed.extend(&f.path);
        }
        for l in links {
            let (a, b) = sides(l);
            let path = self.path(l);
            if a == b {
                fixed.extend(path);
            } else if a && let Some(i) = path.iter().rposition(|id| selected.contains(id)) {
                // 出线中选中的点和它的所有上游点，都随上游节点进入子图。
                fixed.extend(&path[..=i]);
            }
        }
        // 一个输入只接一条外部线。如果同一来源的多条入线路径不同，父图只留
        // 它们的公共前缀，各自的尾段放到子图。仍有外部用户的分叉不能合并，
        // 按最后一个被固定的点区分接口，以免更改其它节点的路径。
        let mut groups = HashMap::<_, (&[u64], Vec<usize>)>::new();
        let mut cuts = vec![0; links.len()];
        for (i, l) in links.iter().enumerate() {
            let path = self.path(l);
            let locked = path.iter().take_while(|id| fixed.contains(id)).count();
            match sides(l) {
                (true, false) => cuts[i] = locked,
                (false, true) => {
                    let group = (key(slot(l, 1)), port(l, 2)?, path[..locked].last().copied());
                    let end = path[locked..]
                        .iter()
                        .position(|id| selected.contains(id))
                        .map_or(path.len(), |n| locked + n);
                    let head = &path[..end];
                    let (common, members) = groups.entry(group).or_insert((head, vec![]));
                    let count = common.iter().zip(head).take_while(|(a, b)| a == b).count();
                    *common = &common[..count];
                    members.push(i);
                }
                _ => cuts[i] = path.len(),
            }
        }
        for (prefix, members) in groups.into_values() {
            for i in members {
                cuts[i] = prefix.len();
            }
        }
        Ok(cuts)
    }
}

/// 目录审计只在已经展开的临时副本上操作。在每条涉及选区的线上补两个可辨认的
/// 测试点，一个靠近起点，一个靠近终点，再将选区打包并展开。使用节点在选区内的
/// 序号比较端点，允许展开时重编节点与边 ID。全程不保存或提交工作流。
pub fn audit(flat: &V, scope: Option<usize>, selection: &[usize], catalog: &V) -> Result<usize> {
    let mut test = flat.clone();
    let g = graph_mut(&mut test, scope);
    let mut routes = Routes::read(g)?;
    let selected: HashSet<_> = selection
        .iter()
        .map(|&i| key(&g["nodes"][i]["id"]))
        .collect();
    let mut marks = HashSet::new();
    let first = next_id(flat)?;
    let mut count = 0;
    for (i, l) in list(&g["links"]).iter().enumerate() {
        let a = selected.contains(&key(slot(l, 1)));
        let b = selected.contains(&key(slot(l, 3)));
        if !a && !b {
            continue;
        }
        for (j, moving) in [a, b].into_iter().enumerate() {
            let id = first.checked_add(count as u64).context("测试点编号耗尽")?;
            routes.points.push(json!({"id":id,"pos":[i,j]}));
            routes.paths[i].push(id);
            if moving {
                marks.insert(id);
            }
            count += 1;
        }
    }
    if count == 0 {
        return Ok(0);
    }
    routes.write(g)?;
    let (packed, instance) = crate::subgraph::pack(&test, scope, selection, &marks)?;
    let (again, moved) = crate::subgraph::unpack(&packed, scope, &instance, catalog)?;
    let signature = |g: &V, picked: &[usize]| -> Result<_> {
        verify_links(g)?;
        let r = Routes::read(g)?;
        let coords: HashMap<_, _> = r
            .points
            .iter()
            .map(|p| (p["id"].as_u64().unwrap(), Pos2::from(pair(&p["pos"]))))
            .collect();
        let indices: HashMap<_, _> = picked
            .iter()
            .enumerate()
            .map(|(j, &i)| (key(&g["nodes"][i]["id"]), j))
            .collect();
        let mut result = HashMap::new();
        for (l, path) in list(&g["links"]).iter().zip(r.paths) {
            let endpoint = |s| {
                let id = key(slot(l, s));
                (indices.get(&id).copied().ok_or(id), key(slot(l, s + 1)))
            };
            let points: Vec<_> = path.iter().map(|id| coords[id]).collect();
            result.insert((endpoint(1), endpoint(3)), points);
        }
        Ok(result)
    };
    let before = signature(graph(&test, scope), selection)?;
    let after = signature(graph(&again, scope), &moved)?;
    ensure!(before.len() == after.len(), "转换后连线总数变化");
    for (key, points) in before {
        let new = after.get(&key).context("转换后连线端点变化")?;
        ensure!(
            points.len() == new.len() && points.iter().zip(new).all(|(a, b)| a.distance(*b) < 0.01),
            "迁移后分线点路径变化"
        );
    }
    Ok(count)
}
