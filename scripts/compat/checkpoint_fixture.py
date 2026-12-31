"""只用于独立的 18190 测试服务。记录 SDXL 前向输出，可选固定分批。"""
import os

import torch
from comfy import model_management as mm


def _separate_cfg(args):
    """沿用 ComfyUI 原有条件计算和 CFG 合成。仅在对照测试中禁止把两个分支拼成一批。"""
    from comfy.samplers import calc_cond_batch

    positive, negative = args["conds"]
    if positive is None or negative is None:
        raise ValueError("Expected both CFG branches")
    # 保留原来的索引，确保负条件仍作为第二分支传递给模型。
    params = args["input"], args["sigma"], args["model_options"]
    cond, _ = calc_cond_batch(args["model"], [positive, None], *params)
    _, uncond = calc_cond_batch(args["model"], [None, negative], *params)
    return [cond, uncond]


class TrackCheckpoint:
    RETURN_TYPES = ("MODEL", "VAE", "BCUI_STATS")
    RETURN_NAMES = ("model", "vae", "stats")
    FUNCTION = "track"
    CATEGORY = "Better-CUI/tests"

    @classmethod
    def INPUT_TYPES(cls):
        return {"required": {"model": ("MODEL",), "vae": ("VAE",)}}

    @classmethod
    def IS_CHANGED(cls, **kwargs):
        # 让下游实际采样。即使测试者省略 --cache-none 也不会误读上次结果。
        return float("nan")

    def track(self, model, vae):
        stats = dict(device=str(mm.get_torch_device()), unet=0, decoder=0, cuda_allocated=0)

        if os.environ.get("BETTER_CUI_TEST_SPLIT_CFG") == "1":
            # 只给本次测试输出的 ModelPatcher 设置回调，防止污染加载器缓存。
            model = model.clone()
            model.set_model_sampler_calc_cond_batch_function(_separate_cfg)
            stats["split_cfg"] = True

        def attach(stage, name):
            old = getattr(stage, "_better_cui_test_hook", None)
            if old is not None:
                old.remove()

            def record(module, inputs, result):
                if not isinstance(result, torch.Tensor) or not result.is_cuda:
                    raise RuntimeError(f"Expected CUDA {name} output")
                stats[name] += 1
                stats[name + "_device"] = str(result.device)
                stats["cuda_allocated"] = max(stats["cuda_allocated"],
                                              torch.cuda.memory_allocated(result.device))

            # 只保留标量，避免监测代码延长 GPU 张量及计算图的生命周期。
            stage._better_cui_test_hook = stage.register_forward_hook(record)

        attach(model.model.diffusion_model, "unet")
        attach(vae.first_stage_model.decoder, "decoder")
        return model, vae, stats


NODE_CLASS_MAPPINGS = {"BCUI_TrackCheckpoint": TrackCheckpoint}
