#pragma once

namespace ffi {
    /// 由 Tauri 的 mobile_entry_point 导出，负责启动事件循环和创建主窗口。
    extern "C" void start_app();
}
