"""隔离服务专用。用可中断的短等待让其他请求稳定进入队列，无需模型。"""
import time
import comfy.model_management


class QueueMarker:
    @classmethod
    def INPUT_TYPES(cls):
        return {"required": {"marker": ("STRING", {"default": "q"}),
                             "delay_ms": ("INT", {"default": 100, "min": 0, "max": 8000})}}

    RETURN_TYPES = ("STRING",)
    FUNCTION = "wait_for_slot"
    CATEGORY = "Better-CUI tests"

    @classmethod
    def IS_CHANGED(cls, **kwargs):
        # 重复提交同一标记也必须经过执行阶段，以覆盖连续多次置顶。
        return float("nan")

    def wait_for_slot(self, marker, delay_ms):
        end = time.monotonic() + min(8000, max(0, delay_ms)) / 1000
        while time.monotonic() < end:
            comfy.model_management.throw_exception_if_processing_interrupted()
            time.sleep(0.025)
        return (marker,)


NODE_CLASS_MAPPINGS = {"BetterTestQueueMarker": QueueMarker}
