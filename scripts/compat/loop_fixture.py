"""用可解析的帧编号与无声轨迹检查上游补帧、环绕和裁剪。
模型由 BCUI_UnitModel 提供。只替换大型扩散网络的预测和两套 VAE 的数值计算。
"""
import torch
from comfy.nested_tensor import NestedTensor
from comfy.patcher_extension import WrappersMP


class Video:
    def decode(self, tensor):
        # 每组 5 个潜变量对应 17 帧，输出红通道记录该帧对应的潜变量序号。
        indices = torch.arange(tensor.shape[2]).repeat_interleave(
            torch.tensor(([1, 4, 4, 4, 4] * tensor.shape[2])[:tensor.shape[2]]))
        pixels = tensor[0, 0, indices, 0, 0].reshape(-1, 1, 1, 1)
        rgb = torch.cat((pixels, torch.zeros_like(pixels), 1 - pixels), dim=3)
        return rgb.expand(-1, 48, 64, 3).contiguous()


class Audio:
    audio_sample_rate = 8000

    def decode(self, tensor):
        # 无声输出，只检查样本数，保持时间轴每秒 40 个音频潜变量的比例。
        return torch.zeros((1, tensor.shape[-1] * 200, 1))


class Probe:
    @classmethod
    def INPUT_TYPES(cls):
        return {"required": {"model": ("MODEL",)}}

    RETURN_TYPES = ("LATENT", "VAE", "VAE", "STRING")
    FUNCTION = "run"
    CATEGORY = "Better-CUI/tests"

    def run(self, model):
        wrapper, = model.get_all_wrappers(WrappersMP.DIFFUSION_MODEL)
        opts = dict(model.model_options["transformer_options"])
        # 两个完整片段加尾段。两次旋转下的预测都必须能回到原始时序。
        video = torch.arange(12).reshape(1, 1, 12, 1, 1).float() / 10
        audio = torch.zeros((1, 1, 1, 65))
        opts.update(sigmas=torch.zeros(1), minimax_h3_loop_noise_swap=torch.zeros_like(video))
        calls = []

        def identity(pair, *args, **kwargs):
            calls.append(pair[0].shape[2])
            return pair

        v, a = wrapper(identity, [video, audio], None, None, opts)
        if not torch.equal(v[:, :, :10], video[:, :, :10]) or not torch.equal(v[:, :, 10:], video[:, :, :2]):
            raise ValueError("loop phase mismatch")
        report = f"calls={len(calls)} padded={calls[0]} rotate={opts['minimax_h3_loop_rotate']}"
        return ({"samples": NestedTensor([v, a])}, Video(), Audio(), report)


class TraceClip:
    """记录核心节点实际交给文本编码器的引用顺序。只用于合成输入。"""

    def tokenize(self, prompt, minimax_ref_items):
        return [item["type"] for item in minimax_ref_items]

    def encode_from_tokens_scheduled(self, tokens):
        return [[torch.zeros((1, 1, 1)), {"order": ",".join(tokens)}]]


class Refs:
    @classmethod
    def INPUT_TYPES(cls):
        return {"required": {}}

    RETURN_TYPES = ("CLIP", "IMAGE", "IMAGE", "AUDIO")
    FUNCTION = "make"
    CATEGORY = "Better-CUI/tests"

    def make(self):
        silent = {"sample_rate": 8000, "waveform": torch.zeros((1, 1, 8000))}
        return TraceClip(), torch.zeros((5, 64, 64, 3)), torch.ones((5, 64, 64, 3)), silent


class Trace:
    @classmethod
    def INPUT_TYPES(cls):
        return {"required": {"conditioning": ("CONDITIONING",)}}

    RETURN_TYPES = ("STRING",)
    FUNCTION = "read"
    CATEGORY = "Better-CUI/tests"

    def read(self, conditioning):
        return (conditioning[0][1]["order"],)
