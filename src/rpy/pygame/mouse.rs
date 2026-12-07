//! pygame.mouse 绑定（2026-10-24 自 native_pygame.rs 拆分；body 原样搬运）。
#![allow(unused_imports)]
use rustpython_derive::{pymodule, pyclass, FromArgs};
use crate::rpy::{bridge, args};
use crate::rpy::pygame::pygame::{PySurface, PySurfaceSession, PyScreen, PyScreenSession, PyColor};
use rustpython_vm::{
    PyObjectRef, Py, PyPayload, PyRef, PyResult, VirtualMachine,
    function::{FuncArgs, PyComparisonValue},
    types::{Comparable, Constructor, PyComparisonOp, Representable},
    builtins::{PyModule, PyStr, PyStrRef, PyType},
};
use std::cell::Cell;
#[pymodule]
    pub mod mouse {
        use crate::rpy::args::SfPoint;
        use rustpython_vm::VirtualMachine;

        /// 鼠标位置（**逻辑中心系**：原点在画布中心、y 向上、单位 = 画布
        /// 逻辑像素；事件泵前为 (0, 0)）。物理像素 ÷ 画布缩放的换算由引擎
        /// 的 map_point 完成——脚本侧不要再减 W/2 或翻 y。
        #[pyfunction]
        fn get_pos(_vm: &VirtualMachine) -> (i32, i32) {
            starfish_pygame::mouse::get_pos()
        }

        /// 左/中/右三键按下态（pygame 惯例）。
        #[pyfunction]
        fn get_pressed(_vm: &VirtualMachine) -> (bool, bool, bool) {
            starfish_pygame::mouse::get_pressed()
        }

        /// 相对位移（自上次 get_rel 调用起；连续调用逐段累加）。
        #[pyfunction]
        fn get_rel(_vm: &VirtualMachine) -> (i32, i32) {
            starfish_pygame::mouse::get_rel()
        }

        /// 光标可见态（窗口层 set_cursor_visible；移动端无光标语义）。
        #[pyfunction]
        fn set_visible(visible: bool, _vm: &VirtualMachine) {
            starfish_pygame::mouse::set_visible(visible)
        }

        /// 光标可见态查询。
        #[pyfunction]
        fn get_visible(_vm: &VirtualMachine) -> bool {
            starfish_pygame::mouse::get_visible()
        }

        /// 鼠标抓取（限定客户区内逃不出——FPS 沉浸式定约 2026-11-20；
        /// 与 set_visible(False) 组合 = 隐藏光标 + 锁窗内自由转向。
        /// web = no-op 降级[Pointer Lock 挂账]，移动端 = no-op）。
        #[pyfunction]
        fn set_grab(grabbed: bool, _vm: &VirtualMachine) {
            starfish_pygame::mouse::set_grab(grabbed)
        }

        /// 鼠标抓取态（窗口层真值；web/移动恒 false）。
        #[pyfunction]
        fn get_grab(_vm: &VirtualMachine) -> bool {
            starfish_pygame::mouse::get_grab()
        }

        /// 窗口鼠标聚焦态（简化：与键盘聚焦同源）。
        #[pyfunction]
        fn get_focused(_vm: &VirtualMachine) -> bool {
            starfish_pygame::mouse::get_focused()
        }

        /// 相对鼠标模式（raw input）：开启后光标被限制 / 隐藏，`get_rel()`
        /// 从"位置差分"切成"硬件增量累加"——转向不再受窗口边界支配，
        /// 可以在固定尺寸窗口里无限绕 360°。
        ///
        /// 各端机制：Windows `RAWMOUSE`（WM_INPUT）/ macOS
        /// `CGGetLastMouseDelta` / Wayland `zwp_relative_pointer_v1` /
        /// Web Pointer Lock（**需在用户手势里调用**，否则浏览器拒绝）。
        /// 移动端 no-op。
        ///
        /// 用法（FPS 视角）：
        /// ```python
        /// if not pygame.mouse.set_relative(True):
        ///     print("这台机器/这个浏览器不支持相对模式")
        /// while running:
        ///     dx, dy = pygame.mouse.get_rel()
        ///     yaw += dx * SENS
        ///     pitch = clamp(pitch + dy * SENS, -89, 89)   # y 向上，下移 dy 为负
        /// ```
        ///
        /// 返回底层是否真的进入了相对模式：Wayland 合成器不支持
        /// pointer-constraints、浏览器拒绝 Pointer Lock 时为 `False`，
        /// 此时 `get_rel()` 仍是位置差分。
        #[pyfunction]
        fn set_relative(enable: bool, _vm: &VirtualMachine) -> bool {
            starfish_pygame::mouse::set_relative(enable)
        }

        /// 相对模式态——底层**实际**状态，不是调用意图（请求被平台拒绝
        /// 时为 `False`）。
        #[pyfunction]
        fn is_relative(_vm: &VirtualMachine) -> bool {
            starfish_pygame::mouse::is_relative()
        }

        /// warp 光标（垫底：仅更新状态表，不扭曲真实光标、无合成事件
        /// ——starfish-window v1 无光标扭曲能力）。
        #[pyfunction]
        fn set_pos(pos: SfPoint, _vm: &VirtualMachine) {
            starfish_pygame::mouse::set_pos(pos.0, pos.1)
        }
    }

    // ── gamepad：手柄查询（base gamepad 状态表，宿主泵每帧排水）──────
    // 命名定约（架构文档 §二）：替代 joystick+controller 两名，按钮语义
    // 对齐 SDL/标准布局。常量 = 整数索引（pygame.controller 同惯例；
    // Web Gamepad API 同序，映射表 = starfish BUTTON_ORDER/AXIS_ORDER，

pub(crate) use mouse::module_def;
