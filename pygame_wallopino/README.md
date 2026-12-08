# pygame_wallopino

桌面壁纸适配层（Windows-only）——[wallopino](https://github.com/amir-frjn/wallopino)
0.1.1 的原生风格封装，供 `pygamest` 的 `pygame_wallopino` Python 模块使用。

本 crate 是 **pygamest 仓的子目录**（`pygame-rs/pygame_wallopino/`），以 path
依赖挂在宿主上，不单独出仓——它只服务这一个绑定面。

## 定位

把本进程窗口 reparent 进 Windows 桌面层级（Progman / WorkerW），排在桌面
图标背后，成为**可交互的动态壁纸**。

本 crate 只做三件事：

1. **类型可名化** —— 上游 `wallopino::platform` 是私有模块，`MonitorInfo` /
   `Vector2Platform` 写不进函数签名。这里换成 `Monitor` 与 `(f32, f32)`。
2. **错误统一** —— 上游混用 `windows::core::Error` 与 `Box<dyn Error>`，
   这里统一成 `String`。
3. **句柄解耦** —— 进出全是 `isize`，不要求调用方认识 `windows` crate 的
   `HWND`。

不做 pyclass、不做线程池、不藏会话。

## 用法

```rust
use pygame_wallopino as wpi;

let mut w = wpi::Wallpaper::attach(hwnd, None, false)?; // None = 整块虚拟桌面
w.start_watcher(100)?;
let (x, y) = w.mouse_pos();
w.detach()?;
```

```rust
// 全局输入转发（贴桌面后窗口收不到普通鼠标消息时用）
let mut f = wpi::forward(hwnd, None, true, false)?;
f.pause();
f.resume();
f.exit()?;
```

## 平台

仅 Windows。非 Windows 目标上本 crate 是空壳（上游 `wallopino` 同样），
调用方用 `cfg(target_os = "windows")` 门控。

## 硬约束

- `wallopino::AttachWindow` 是 `!Send + !Sync` —— 只能在创建它的线程用。
- `attach` 之后窗口被 reparent 成 `WS_CHILD` 并按显示器尺寸重排，
  **不要再调改窗口尺寸的接口**（`set_mode` 等）。
- 进程异常退出不保证恢复壁纸，`detach()` 显式调用才可靠（Drop 兜底）。

## License

MPL-2.0。
