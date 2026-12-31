"""隔离推理测试节点。为 ComfyUI 的原生 KSampler 和 VAEDecode 构造小型随机网络。
不读写模型目录，不下载权重。输出只适合检验采样、预览和设备分工，不能用于评判画质。
"""
import json
import math
import torch
from comfy import model_management as mm, model_patcher, sd, supported_models
from comfy.ldm.models.autoencoder import AutoencoderKL


def init_weights(module, generator):
    """ComfyUI 的免初始化层需要逐个填充，不能依赖未初始化内存或全局 RNG。"""
    with torch.no_grad():
        for name, p in module.named_parameters():
            if p.ndim >= 2:
                p.normal_(std=0.48 / math.sqrt(math.prod(p.shape[1:])), generator=generator)
            elif name.endswith("weight"):
                p.fill_(1)
            else:
                p.zero_()


class TinyDiffusion:
    RETURN_TYPES = ("MODEL", "CONDITIONING", "CONDITIONING", "VAE", "BCUI_STATS")
    RETURN_NAMES = ("model", "positive", "negative", "vae", "stats")
    FUNCTION = "build"
    CATEGORY = "Better-CUI/tests"

    @classmethod
    def INPUT_TYPES(cls):
        return {"required": {}}

    @classmethod
    def IS_CHANGED(cls):
        # 每次复测都必须真正经过采样与解码，不能复用上次的历史图片。
        return float("nan")

    def build(self):
        device = mm.get_torch_device()
        rng = torch.Generator(device="cpu").manual_seed(0xB3C01)
        stats = {"device": str(device), "unet": 0, "decoder": 0, "cuda_allocated": 0}
        config = supported_models.SD15(dict(
            image_size=32, in_channels=4, model_channels=32, out_channels=4,
            num_res_blocks=[1, 1], channel_mult=[1, 2], use_spatial_transformer=True,
            transformer_depth=[0, 1], transformer_depth_middle=1,
            transformer_depth_output=[0, 0, 1, 1], context_dim=32, legacy=False,
        ))
        config.set_inference_dtype(torch.float32, None)
        net = config.get_model({}, device=torch.device("cpu"))
        init_weights(net.diffusion_model, rng)
        model = model_patcher.ModelPatcher(net, load_device=device, offload_device=torch.device("cpu"))
        params = dict(embed_dim=4, ddconfig=dict(double_z=True, z_channels=4, resolution=256,
                      in_channels=3, out_ch=3, ch=32, ch_mult=[1, 1, 2, 2],
                      num_res_blocks=1, attn_resolutions=[], dropout=0.0))
        # 显式指定极小的通道数，模型检测会将普通 SD VAE 默认解释为 128 通道。
        original = AutoencoderKL(**params)
        init_weights(original, rng)
        vae = sd.VAE(sd=original.state_dict(), config={"params": params},
                     device=device, dtype=torch.float32)
        cond = torch.randn(1, 8, 32, generator=rng)

        def measure(key):
            def hook(module, inputs, output):
                # 只统计真实前向结果张量的设备，不从系统显卡名称推断。
                if not isinstance(output, torch.Tensor) or output.device.type != device.type:
                    raise RuntimeError(f"{key} output did not use {device.type}")
                stats[key] += 1
                stats[key + "_device"] = str(output.device)
                if output.is_cuda:
                    stats["cuda_allocated"] = max(stats["cuda_allocated"],
                                                  torch.cuda.memory_allocated(output.device))
            return hook

        net.diffusion_model.register_forward_hook(measure("unet"))
        vae.first_stage_model.decoder.register_forward_hook(measure("decoder"))
        return model, [[cond, {}]], [[torch.zeros_like(cond), {}]], vae, stats


class DeviceReport:
    """连接解码后的图片作为执行依赖，不提前读取 GPU 计数。"""
    RETURN_TYPES = ()
    OUTPUT_NODE = True
    FUNCTION = "report"
    CATEGORY = "Better-CUI/tests"

    @classmethod
    def INPUT_TYPES(cls):
        return {"required": {"stats": ("BCUI_STATS",), "image": ("IMAGE",)}}

    def report(self, stats, image):
        if not torch.isfinite(image).all() or image.std().item() < 0.001:
            raise RuntimeError("Invalid decoded image")
        data = dict(stats, shape=list(image.shape))
        print("BCUI_INFERENCE", json.dumps(data), flush=True)
        return {"ui": {"text": [json.dumps(data)]}}


NODE_CLASS_MAPPINGS = {"BCUI_TinyDiffusion": TinyDiffusion, "BCUI_DeviceReport": DeviceReport}

