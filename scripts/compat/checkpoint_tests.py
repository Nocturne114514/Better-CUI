"""不启动 ComfyUI，不读本机权重。用小文件验证隔离副本和 PNG 归属检查。"""
import json
import tempfile
import unittest
from io import BytesIO
from pathlib import Path
from unittest.mock import patch

from PIL import Image
from PIL.PngImagePlugin import PngInfo

from checkpoint_local import ALIAS, stage, verify_split, verify_upload
from inference import same_execution, verify_nested_output


class StagingTests(unittest.TestCase):
    def setUp(self):
        td = tempfile.TemporaryDirectory()
        self.addCleanup(td.cleanup)
        self.root = Path(td.name)
        self.source = self.root / "本地 权重.safetensors"
        self.source.write_bytes(bytes(range(256)) * 50)
        self.before = self.source.read_bytes()

    def tearDown(self):
        self.assertEqual(self.source.read_bytes(), self.before)

    def test_single_file_and_no_replacement(self):
        # 真实目录可能有多个模型，专用目录只注册显式指定的那一个。
        (self.root / "other.safetensors").write_bytes(b"other")
        config = stage(self.source, self.root)
        folder = Path(json.loads(config.read_text("utf8"))["sdxl_local"]["base_path"])
        self.assertEqual(list(folder.iterdir()), [folder / ALIAS])
        self.assertEqual((folder / ALIAS).read_bytes(), self.before)
        with self.assertRaises(FileExistsError):
            stage(self.source, self.root)

    def test_bad_copy_does_not_publish_config(self):
        with patch("checkpoint_local.hashlib.file_digest") as digest:
            digest.return_value.digest.return_value = b"wrong"
            with self.assertRaises(OSError):
                stage(self.source, self.root)
        self.assertFalse((self.root / "models.yaml").exists())

    def test_empty_or_no_space(self):
        empty = self.root / "empty.safetensors"
        empty.touch()
        with self.assertRaises(ValueError):
            stage(empty, self.root)
        with patch("checkpoint_local.shutil.disk_usage") as usage:
            usage.return_value.free = 1
            with self.assertRaises(ValueError):
                stage(self.source, self.root)
        self.assertFalse((self.root / "weights").exists())

    def test_reuse_requires_exactly_one_original_file(self):
        folder = self.root / "input"
        folder.mkdir()
        original = self.root / "result.png"
        Image.new("RGB", (2, 2)).save(original)
        upload = folder / "Better-CUI-test.png"
        with self.assertRaises(RuntimeError):
            verify_upload(self.root, original)
        # 尺寸和 RGB 相同，元数据不同也要拒绝。
        info = PngInfo()
        info.add_text("workflow", "{}")
        Image.new("RGB", (2, 2)).save(upload, pnginfo=info)
        with self.assertRaises(RuntimeError):
            verify_upload(self.root, original)
        upload.write_bytes(original.read_bytes())
        self.assertIn("byte_match", verify_upload(self.root, original))
        (folder / "Better-CUI-copy.png").write_bytes(original.read_bytes())
        with self.assertRaises(RuntimeError):
            verify_upload(self.root, original)

    def test_split_requires_two_reports_and_the_expected_batch_count(self):
        good = 'BCUI_INFERENCE {"split_cfg": true, "unet": 16}'
        verify_split([good, "Prompt executed in 0.20 seconds", good])
        # 动态分批碰巧跑满 16 次也不能算受控模式。复用图若误跑采样会多出第三行。
        for reports in ([], [good], [good] * 3, [good, 'BCUI_INFERENCE {"unet": 16}'],
                        [good, good.replace("16", "15")]):
            with self.subTest(reports=reports), self.assertRaises(RuntimeError):
                verify_split(reports)

    def test_backend_fingerprint_is_not_an_input(self):
        node = {"class_type": "BCUI_TrackCheckpoint", "inputs": {"is_changed": 3}}
        expected = {"9": node}
        recorded = {"9": {**node, "is_changed": [float("nan")]}}
        self.assertTrue(same_execution(expected, recorded))
        self.assertFalse(same_execution(expected, {"9": {**node, "extra": 1}}))
        recorded["9"]["inputs"] = {"is_changed": 4}
        self.assertFalse(same_execution(expected, recorded))
        self.assertFalse(same_execution(expected, {}))

    def test_unrelated_png_even_with_identical_pixels(self):
        # 像素完全相同也须比对输入图和执行图，不能沿用上一次排队的 PNG。
        workflow = {"nodes": [{"id": 11}]}
        api = {"11:12:3": {"class_type": "KSampler", "inputs": {"seed": ["10", 0]}}}
        path = self.root / "workflow.json"
        path.write_text(json.dumps(workflow), "utf8")
        for field in ("valid", "workflow", "prompt", "missing"):
            info = PngInfo()
            if field != "missing":
                info.add_text("workflow", json.dumps({} if field == "workflow" else workflow))
                info.add_text("prompt", json.dumps({} if field == "prompt" else api))
            buf = BytesIO()
            Image.new("RGB", (2, 1)).save(buf, "PNG", pnginfo=info)
            with self.subTest(field=field), Image.open(buf) as image:
                image.load()
                if field == "valid":
                    verify_nested_output(image, path, api)
                else:
                    with self.assertRaises(ValueError):
                        verify_nested_output(image, path, api)


if __name__ == "__main__":
    unittest.main()
