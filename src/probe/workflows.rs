//! 真实画布离线巡检。一次只持有一个文档，在同一个原生窗口中依次测量所有定义。
//! 日志只允许使用数字索引和结构计数。加载错误可能包含节点值或路径，向外只报告序号。
use crate::{app::App, graph};
use anyhow::{Result, anyhow, ensure};
use std::path::{Path, PathBuf};

pub struct Tour {
    pending: std::vec::IntoIter<PathBuf>,
    file: usize,
    next_sub: usize,
    graphs: usize,
    pub hidden: bool,
    one_scene: bool,
    minimap: bool,
}

impl Tour {
    /// 7 秒包含一轮完整的水平平移和多轮缩放。不同画布之间重置计时，
    /// 文件解析与切换时间不计入帧间隔，显存计量器则贯穿整个进程。
    pub const SECONDS: f32 = 7.0;

    pub fn begin(dir: &Path) -> Result<(Self, App)> {
        Self::options(dir, false, true, None)
    }

    /// 文件序号从 1 开始，子图序号从 0 开始。复测慢画布仍走巡检的输入隔离，
    /// 不向应用传递文件名，也不必复制用户文件到新的工作目录。
    pub fn options(
        dir: &Path,
        hidden: bool,
        minimap: bool,
        only: Option<(usize, Option<usize>)>,
    ) -> Result<(Self, App)> {
        let mut files = Vec::new();
        for item in std::fs::read_dir(dir)? {
            let entry = item?;
            let path = entry.path();
            if entry.file_type()?.is_file()
                && path
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
            {
                files.push(path);
            }
        }
        files.sort();
        ensure!(!files.is_empty(), "目录中没有工作流 JSON");
        let (file, sub) = only.unwrap_or((1, None));
        ensure!((1..=files.len()).contains(&file), "巡检文件编号超出范围");
        let mut pending = files.into_iter();
        if file > 1 {
            pending.nth(file - 2);
        }
        let mut tour = Self {
            pending,
            file: file - 1,
            hidden,
            one_scene: only.is_some(),
            minimap,
            next_sub: 0,
            graphs: 0,
        };
        let mut app = tour.load()?;
        if let Some(index) = sub {
            ensure!(
                index < graph::subgraphs(&app.doc).len(),
                "巡检子图编号超出范围"
            );
            app.navigate(Some(index));
        }
        tour.describe(&app, sub);
        Ok((tour, app))
    }

    fn load(&mut self) -> Result<App> {
        self.file += 1;
        self.next_sub = 0;
        let path = self
            .pending
            .next()
            .ok_or_else(|| anyhow!("工作流列表已结束"))?;
        let doc = graph::load(&path).map_err(|_| anyhow!("无法读取第 {} 个工作流", self.file))?;
        // 保留画布所需的真实数据，不给应用可覆盖的源文件路径和可连接的后端地址。
        // 覆盖桌面默认开启的小地图，主图与子图切换必须刷新投影和连线。
        let mut app = App::new(doc, None, String::new());
        app.minimap.visible = self.minimap;
        Ok(app)
    }

    fn describe(&mut self, app: &App, scope: Option<usize>) {
        self.graphs += 1;
        let g = app.g();
        let name = scope.map_or_else(|| "root".to_owned(), |i| i.to_string());
        println!(
            "workflow={} scope={name} nodes={} links={} groups={}",
            self.file,
            graph::list(&g["nodes"]).len(),
            graph::list(&g["links"]).len(),
            graph::list(&g["groups"]).len()
        );
    }

    /// 按定义计数，同一子图有多个实例也只测一次。false 表示最后一张画布已测完。
    pub fn advance(&mut self, app: &mut App) -> Result<bool> {
        if self.one_scene {
            println!("single_scene=complete");
            return Ok(false);
        }
        if self.next_sub < graph::subgraphs(&app.doc).len() {
            let sub = Some(self.next_sub);
            self.next_sub += 1;
            app.navigate(sub);
            self.describe(app, sub);
        } else if self.pending.len() > 0 {
            *app = self.load()?;
            self.describe(app, None);
        } else {
            println!("tour files={} graphs={}", self.file, self.graphs);
            return Ok(false);
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn each_definition_once_then_new_document() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let source = include_str!("../../examples/subgraph.json");
        let path = dir.path().join("a.JSON");
        fs::write(&path, source)?;
        fs::write(
            dir.path().join("b.json"),
            include_str!("../../examples/gradient.json"),
        )?;
        fs::create_dir(dir.path().join("skip.json"))?;
        let (mut tour, mut app) = Tour::begin(dir.path())?;
        let count = graph::subgraphs(&app.doc).len();
        assert!(count > 0);
        for i in 0..count {
            assert!(tour.advance(&mut app)?);
            assert!(std::ptr::eq(app.g(), graph::graph(&app.doc, Some(i))));
        }
        assert!(tour.advance(&mut app)?);
        assert!(std::ptr::eq(app.g(), &app.doc));
        assert!(app.path.is_none() && app.base.is_empty());
        assert!(!tour.advance(&mut app)?);
        assert_eq!((tour.file, tour.graphs), (2, count + 2));
        assert_eq!(fs::read_to_string(path)?, source);
        Ok(())
    }

    #[test]
    fn minimap_single_scene_uses_same_order_and_never_advances() -> Result<()> {
        let dir = tempfile::tempdir()?;
        fs::write(
            dir.path().join("b.json"),
            include_str!("../../examples/subgraph.json"),
        )?;
        fs::write(
            dir.path().join("a.json"),
            include_str!("../../examples/gradient.json"),
        )?;
        for scene in [(0, None), (1, Some(0)), (3, None)] {
            assert!(Tour::options(dir.path(), true, false, Some(scene)).is_err());
        }
        let (mut tour, mut app) = Tour::options(dir.path(), true, false, Some((2, Some(0))))?;
        assert!(tour.hidden && !app.minimap.visible && app.path.is_none() && app.base.is_empty());
        assert!(std::ptr::eq(app.g(), graph::graph(&app.doc, Some(0))));
        assert!(!tour.advance(&mut app)?);
        Ok(())
    }

    #[test]
    fn blank_or_broken_input_cannot_pass_or_echo_content() -> Result<()> {
        let dir = tempfile::tempdir()?;
        assert!(Tour::begin(dir.path()).is_err());
        fs::write(dir.path().join("private.json"), "private text")?;
        let error = Tour::begin(dir.path()).err().unwrap();
        assert_eq!(format!("{error:#}"), "无法读取第 1 个工作流");
        Ok(())
    }
}
