
//! SurfaceSession/Screen/Session/Color——#[pyclass] struct+impl
//! 必须同宿 pymodule）+ init/quit 占位 + targets MRT 会话入口；子模块
//! 在各 mods/*.rs，由 registry 按依赖序挂载（event 先于 key）。
//! Rect 类型已退役（2026-10-24 定约：GPU 全帧 present 无脏矩形语义，
//! 碰撞/触发器归物理引擎）——绘制面无返回值，区域几何用 IRect 载体。

use rustpython_derive::pymodule;
#[pymodule(name = "pygame")]
pub mod pygame {
    use std::cell::Cell;
    use crate::rpy::{bridge, args};
    use starfish_pygame::render::{DrawTarget, Surface as SfSurface};
    use rustpython_derive::{pyclass};
    use rustpython_vm::types::Constructor;
    use rustpython_vm::convert::TryFromObject;
    use rustpython_vm::{
        PyObjectRef, Py, PyObject, PyPayload, PyRef, PyResult, VirtualMachine,
        function::{FuncArgs, PyComparisonValue},
        types::{Comparable, PyComparisonOp, Representable},
        builtins::{PyStr, PyType},
    };
    use starfish_pygame::color::Color as EngineColor;
    use crate::rpy::args::{SfColor, SfPoint, SfRect};
    // 默认字体 = 资源下沉到 starfish-pygame（`font::DEFAULT_FONT`，
    // Antonio-Regular + SIL OFL 随附——本仓不再携带字体文件，宿主
    // 零配置共用一份，接口行为一致；2026-11-28 下沉批次）
    pub(crate) const DEFAULT_FONT: &[u8] = starfish_pygame::font::DEFAULT_FONT;

    // ── Surface：starfish Surface 直通句柄（批次 F）─────────────────
    // payload = owned starfish Surface（无 Clone/Debug/生命周期参数；
    // 全 API &self 内部可变性）。构造/使用须在 display init 后（GPU 槽）。
    #[derive(PyPayload)]
    #[pyattr]
    #[pyclass(name = "Surface", unhashable = true)]
    pub(crate) struct PySurface {
        /// Arc 共享：render() 会话对象与本体共享同一 Surface（离屏批量绘制）
        pub(crate) surface: std::sync::Arc<SfSurface>,
    }

    impl PySurface {
        /// 会话/transform/image 共用的尺寸读取
        pub(crate) fn size(&self) -> (u32, u32) {
            self.surface.size()
        }
    }

    impl std::fmt::Debug for PySurface {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            let (w, h) = self.size();
            f.write_str(&format!("Surface({}x{})", w, h))
        }
    }

    impl Constructor for PySurface {
        /// Surface((w, h), depth_buffer=False)：GPU 需已 init（构造/使用须在
        /// display init 后——与真 pygame 的差异，文档标注）。depth_buffer=
        /// 深度缓冲（绑定定约 §九.2——`depth=` 为真 pygame bpp 语义，禁用）。
        type Args = crate::rpy::args::SurfaceArgs;

        fn py_new(
            _cls: &Py<PyType>,
            args: Self::Args,
            _vm: &VirtualMachine,
        ) -> PyResult<Self> {
            let size = (args.size.0.max(0) as u32, args.size.1.max(0) as u32);
            let surface = if args.depth_buffer.unwrap_or(false) {
                starfish_pygame::render::Surface::with_depth(size)
            } else {
                SfSurface::new(size)
            };
            Ok(Self { surface: std::sync::Arc::new(surface) })
        }
    }

    #[pyclass(with(Constructor, Representable))]
    impl PySurface {
        /// render() -> SurfaceSession：with 会话入口（离屏绘制同 Screen 语法）
        #[pymethod]
        fn render(&self, vm: &VirtualMachine) -> PyResult<PyRef<PySurfaceSession>> {
            Ok(PySurfaceSession {
                surface: self.surface.clone(),
            }
            .into_ref(&vm.ctx))
        }

        /// clear(color=(0,0,0,0))：**下一条 pack GPU 清屏**（离屏面颜色
        /// 附件 load = Clear(色)——曾 write_texture 全尺寸上传捷径 =
        /// 每帧 10.5MB CPU→GPU 拷贝，2026-11-20 改 GPU 清屏；alpha-blend
        /// fill 无法穿透已写像素 = 跨帧堆叠的清屏必要性与 upload 形态
        /// 无关）。color = [r,g,b,a] 0-255（缺省全透明）。
        #[pymethod]
        fn clear(
            &self,
            color: Option<crate::rpy::args::SfColor>,
            vm: &VirtualMachine,
        ) -> PyResult<()> {
            let c: [u8; 4] = color.map(|c| c.0).unwrap_or([0, 0, 0, 0]);
            self.surface.set_clear_bg(Some([
                c[0] as f32 / 255.0,
                c[1] as f32 / 255.0,
                c[2] as f32 / 255.0,
                c[3] as f32 / 255.0,
            ]));
            let _ = vm;
            Ok(())
        }

        /// has_depth() -> bool：是否带深度缓冲（构造期 `depth_buffer=True`
        /// 定格——`render_depth()` 深度会话的前置）
        #[pymethod]
        fn has_depth(&self) -> bool {
            self.surface.has_depth()
        }

        /// set_clip(rect | None)：离屏会话裁剪矩形（后续绘制生效）
        #[pymethod]
        fn set_clip(
            &self,
            rect: rustpython_vm::function::OptionalOption<SfRect>,
            _vm: &VirtualMachine,
        ) {
            // OptionalOption 坑族根修（2026-11-24）——缺省/None/值三态统一
            let rect = rect.flatten();
            self.surface.set_clip(rect.map(|r| {
                [r.x, r.y, r.w, r.h]
            }));
        }

        #[pymethod]
        fn get_size(&self) -> (u32, u32) {
            self.surface.size()
        }

        /// set_alpha(value)：表面级透明度（0..255；blit 时乘进顶点色 alpha
        /// ——批次 L。真 pygame 按源像素 alpha 位与全局值协作，本层恒全局乘）
        #[pymethod]
        fn set_alpha(&self, value: i32) {
            self.surface.set_alpha(value.clamp(0, 255) as u8);
        }

        /// get_alpha() -> int：表面级透明度
        #[pymethod]
        fn get_alpha(&self) -> u8 {
            self.surface.alpha()
        }

        /// fill(color)：整面填充（DrawTarget 直通；无返回值——GPU 全帧
        /// present 无脏矩形概念，Rect 门面已退役）
        #[pymethod]
        fn fill(&self, color: SfColor, _vm: &VirtualMachine) -> PyResult<()> {
            DrawTarget::fill(&*self.surface, [color.0[0], color.0[1], color.0[2], color.0[3]]);
            Ok(())
        }

        /// flush()：显式提交点（mask 回读 / blit 源自动触发外的手动口）
        #[pymethod]
        fn flush(&self, vm: &VirtualMachine) {
            self.surface.flush();
            let _ = vm;
        }

        /// draw_surface_tf(src, mat)：Surface 按显式矩阵贴图（离屏对
        /// 离屏——位置/旋转/缩放/3D 放置全在 mat；self 贴图会 panic——
        /// starfish assert_not_self，文档标注）
        #[pymethod]
        fn draw_surface_tf(
            &self,
            src: PyRef<PySurface>,
            mat: PyRef<crate::rpy::pygame::math::math::PyMat4>,
            vm: &VirtualMachine,
        ) -> PyResult<()> {
            use starfish_pygame::render::DrawTarget;
            DrawTarget::draw_surface_tf(&*self.surface, &src.surface, mat.0.get(), None);
            let _ = vm;
            Ok(())
        }
    }

    impl Comparable for PySurface {
        fn cmp(
            zelf: &Py<Self>,
            other: &PyObject,
            op: PyComparisonOp,
            _vm: &VirtualMachine,
        ) -> PyResult<PyComparisonValue> {
            if op == PyComparisonOp::Eq {
                if let Some(o) = other.downcast_ref::<PySurface>() {
                    return Ok(PyComparisonValue::Implemented(
                        DrawTarget::size(&*zelf.surface) == DrawTarget::size(&*o.surface)
                    ));
                }
            }
            Ok(PyComparisonValue::NotImplemented)
        }
    }

    impl Representable for PySurface {
        fn repr(zelf: &Py<Self>, vm: &VirtualMachine) -> PyResult<PyRef<PyStr>> {
            let (w, h) = DrawTarget::size(&*zelf.surface);
            Ok(vm.ctx.new_str(format!("<Surface({}x{})>", w, h)))
        }
    }

    // ── Surface 会话：离屏绘制目标（与 Screen 会话同语法）─────────
    // Surface 有单一内部 batch——多次绘制经 with_batch 自然累积，
    // __exit__ flush 打包上 GPU（无 Screen 的通道拆分问题）。
    #[derive(PyPayload)]
    #[pyclass(no_attr, module = false, name = "SurfaceSession", unhashable = true)]
    pub(crate) struct PySurfaceSession {
        pub(crate) surface: std::sync::Arc<SfSurface>,
    }

    impl std::fmt::Debug for PySurfaceSession {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("SurfaceSession(<surface>)")
        }
    }

    #[pyclass]
    impl PySurfaceSession {
        #[pymethod]
        fn __enter__(zelf: PyRef<Self>) -> PyRef<Self> {
            zelf
        }

        /// 会话收口：flush 内部 batch 上 GPU（无 present——离屏）
        #[pymethod]
        fn __exit__(&self, _exc_info: FuncArgs, vm: &VirtualMachine) -> bool {
            self.surface.flush();
            let _ = vm;
            false
        }

        #[pymethod]
        fn fill(&self, color: crate::rpy::args::SfColor, vm: &VirtualMachine) -> PyResult<()> {
            use starfish_pygame::render::DrawTarget;
            DrawTarget::fill(&*self.surface, [color.0[0], color.0[1], color.0[2], color.0[3]]);
            let _ = vm;
            Ok(())
        }







        /// draw_surface(src)：画一张离屏面——**位置/旋转/缩放/3D 放置
        /// 全由会话 transform（set_transform / set_pos）承载**（渲染统一
        /// draw 面；旧 blit/blit_transform 退役）。源自动 flush。





        /// reset_transform()：回恒等变换



        /// raw_render(depth=False) -> RawPass：本面底层直绘会话（批次
        /// D）——__exit__ 排程到本面 flush 收口回放。depth 为 kwargs 可选。
        #[pymethod]
        fn raw_render(
            &self,
            args: FuncArgs,
            vm: &VirtualMachine,
        ) -> PyResult<PyRef<crate::rpy::pygame::render::render::PyRawPass>> {
            let depth = args
                .kwargs
                .get("depth")
                .and_then(|o| {
                    use rustpython_vm::convert::TryFromBorrowedObject;
                    bool::try_from_borrowed_object(vm, o).ok()
                })
                .unwrap_or(false);
            crate::rpy::pygame::render::render::raw_pass(
                depth,
                Some(self.surface.clone()),
                vm,
            )
        }

        /// blit_area(src, dest, area, color=None)：UV 子区域贴图
        /// （with_batch push_quad_uv 直通——源面像素坐标子区域一次四边形）
        #[pymethod]
        fn blit_area(&self, args: args::BlitAreaArgs, vm: &VirtualMachine) -> PyResult<()> {
            bridge::blit_area(&*self.surface, &args.src, args.dest, args.area, args.color, vm)
        }

        /// quad(texture, corners, uvs, color)：任意四角贴图（with_batch
        /// push_quad_corners 直通——角点/uv 各 4 组，uv 归一 0..1）
        #[pymethod]
        fn quad(&self, args: args::QuadCornersArgs, vm: &VirtualMachine) -> PyResult<()> {
            bridge::quad_corners(&*self.surface, args, vm)
        }

        /// vertices(topo, points, color)：原始顶点入批（逃逸舱——topo
        /// "triangles"/"lines"；points = [(x, y), ...]；z=0、uv 中心、统一色）
        #[pymethod]
        fn vertices(&self, args: args::VerticesArgs, vm: &VirtualMachine) -> PyResult<()> {
            bridge::vertices(&*self.surface, &args, vm)
        }

        /// geometry(kind, points, indices, color)：索引几何入批
        ///（kind "filled"/"line"；indices 空 = 逐 3 顶点一切三角；
        /// push_geometry 内做 GLES 兼容退化四边形展开）
        #[pymethod]
        fn geometry(&self, args: args::GeometryArgs, vm: &VirtualMachine) -> PyResult<()> {
            bridge::geometry(&*self.surface, &args, vm)
        }


        // ── 客人库叠加通道（批次 48：画中画 / 游戏内面板）──────────
        // 排程到本面 flush 收口（__exit__ 时 batch pack 之后统一执行）；
        // 3D 面须 depth_buffer=True 创建（深度通道硬契约）。

        /// draw_ui(panel)（feature "gui"）：egui 面板画进本面。
        #[cfg(feature = "gui")]
        #[pymethod]
        fn draw_ui(&self, panel: PyObjectRef, vm: &VirtualMachine) -> PyResult<()> {
            crate::rpy::pygame_gui::runtime::draw_ui_on_surface(vm, panel, &self.surface)
        }

        /// draw_debug(renderer, sink)（feature "physics2d"）：2D 调试线
        /// 画进本面；renderer/sink = pygame_physics 对象。
        #[cfg(feature = "physics2d")]
        #[pymethod]
        fn draw_debug(
            &self,
            renderer: PyRef<crate::rpy::pygame_physics::PyDebugLinesRenderer>,
            sink: PyRef<crate::rpy::pygame_physics::PyLineSink>,
            vm: &VirtualMachine,
        ) -> PyResult<()> {
            crate::rpy::pygame_physics::solid::runtime_2d::draw_debug_on_surface(
                renderer,
                sink,
                &self.surface,
                vm,
            )
        }

        /// draw_debug_3d(renderer, sink)（feature "physics3d"）：3D 调试线
        /// 画进本面——**本面须 depth_buffer=True 创建**。
        #[cfg(feature = "physics3d")]
        #[pymethod]
        fn draw_debug_3d(
            &self,
            renderer: PyRef<crate::rpy::pygame_physics::PyDebugLinesRenderer3D>,
            sink: PyRef<crate::rpy::pygame_physics::PyLineSink3D>,
            vm: &VirtualMachine,
        ) -> PyResult<()> {
            crate::rpy::pygame_physics::solid::runtime_3d::draw_debug_3d_on_surface(
                renderer,
                sink,
                &self.surface,
                vm,
            )
        }
    }
    // init/quit 占位函数在本 pymodule 壳尾部（#[pyfunction] 需 pymodule
    // 宏承载）。


    // ── 平台查询（SDL 惯例 get_platform——函数形态防变量覆盖；值 =
    //    编译期注入 PYGST_PLATFORM env 优先，缺省 cfg 推导）──
    #[pyfunction]
    fn get_platform() -> &'static str {
        starfish_pygame::display::platform()
    }

    // ── Screen：set_mode 返回的绘制终点（真身 = Rust 注册表 Screen——
    //    宿主壳/脚本 set_mode 装配；多窗批次 per-id——"main" = 主窗）──
    #[derive(Debug, PyPayload)]
    #[pyclass(no_attr, module = false, name = "Screen", unhashable = true)]
    pub(crate) struct PyScreen {
        pub(crate) id: String,
    }

    #[pyclass]
    impl PyScreen {
        /// 本窗渲染目标（per-id 收敛口）：凡"取自己 Screen"一律走这里。
        /// 多窗批次唯一的漏路由 bug——`PyScreenSession::fill` 曾直接
        /// `display::get_screen()`（单窗下两者等价，多窗下等于恒主窗，
        /// 2026-12-09 实测 panel 全黑）——就是绕过本口造成的。
        fn target(&self) -> &'static starfish_pygame::render::Screen {
            starfish_pygame::display::get_screen_id(&self.id)
        }

        /// ADR-5 with 会话入口：进入 = 开启 RenderPass，退出 = finish 打包
        /// （per-id 会话槽——多窗批次各窗独立）。
        #[pymethod]
        fn render(&self, vm: &VirtualMachine) -> PyResult<PyRef<PyScreenSession>> {
            starfish_pygame::render::session::begin_screen_id(&self.id);
            Ok(PyScreenSession {
                id: self.id.clone(),
            }
            .into_ref(&vm.ctx))
        }

        /// raw_render(depth=False) -> RawPass：底层直绘会话（批次 D，
        /// 2026-11-12 目标级扁平化——从会话摘除）——`with
        /// screen.raw_render() as p:` 记录命令，__exit__ 排程到
        /// present 收口回放（恒在游戏内容之上）。depth 为 kwargs 可选。
        /// 帧纪律 = flip 前任意时点（present 统一消费，登记序）；
        /// 主 2D 词汇仍走会话（gfxdraw/font + fill/quad/blit）。
        #[pymethod]
        fn raw_render(
            &self,
            args: FuncArgs,
            vm: &VirtualMachine,
        ) -> PyResult<PyRef<crate::rpy::pygame::render::render::PyRawPass>> {
            let depth = args
                .kwargs
                .get("depth")
                .and_then(|o| {
                    use rustpython_vm::convert::TryFromBorrowedObject;
                    bool::try_from_borrowed_object(vm, o).ok()
                })
                .unwrap_or(false);
            // 多窗口：raw pass 的目标是"当前 Screen 会话"（begin_screen_id
            // 已按 id 切），所以主窗之外的窗口也能开 raw —— 原来是保守
            // 拦截（v2 面未接线），实测按 id 会话回放照常落地（aurora-wall
            // 面板窗 = 非主窗 raw 直绘，已跑通）。
            crate::rpy::pygame::render::render::raw_pass(depth, None, vm)
        }

        /// raw_compute() -> RawCompute：计算会话（compute pipeline 直绘）
        /// ——`with screen.raw_compute() as p:` 记录
        /// set_pipeline/set_bind_group/dispatch，present 收口回放
        /// （独立 compute pass；2026-11-12 目标级扁平化同 raw_render）。
        #[pymethod]
        fn raw_compute(
            &self,
            vm: &VirtualMachine,
        ) -> PyResult<PyRef<crate::rpy::pygame::render::render::PyRawCompute>> {
            if self.id != "main" {
                return Err(vm.new_runtime_error(
                    "多窗 raw compute 为 v2 面——当前仅主窗（raw_compute on main）",
                ));
            }
            crate::rpy::pygame::render::render::raw_compute_session(vm)
        }

        /// get_size() -> (w, h)：当前窗口/渲染表面尺寸（Web 响应式
        /// canvas 下跟随页面布局变化——脚本查询用）
        #[pymethod]
        fn get_size(&self) -> (u32, u32) {
            self.target().logical_size()
        }

        /// flip()：本窗帧提交（per-id——pygame.display.flip() 恒主窗，
        /// 多窗批次各窗独立 present）。
        #[pymethod]
        fn flip(&self, vm: &VirtualMachine) {
            let _ = vm;
            self.target().present();
        }

        /// render_depth() -> Session：**深度会话**（绘制走深度测试管线，
        /// 深度缓冲随 base 帧清屏清 1.0——3D 内容 / 2.5D 遮挡；绘制 API
        /// 与普通会话一致，重叠图元按深度判定而非画家序；相机 per-call
        /// 传 `camera=`，缺省像素正交）。槽位与普通
        /// Screen 会话共用——开启即替换，`with` 块收口照常打包。
        /// （主屏深度恒开后与 render() 同形态——保留兼容）
        #[pymethod]
        fn render_depth(&self, vm: &VirtualMachine) -> PyResult<PyRef<PyScreenSession>> {
            starfish_pygame::render::session::begin_screen_depth_id(&self.id);
            Ok(PyScreenSession {
                id: self.id.clone(),
            }
            .into_ref(&vm.ctx))
        }

        /// occlusion_probe(count) -> OcclusionProbe：遮挡探针（GPU 可见
        /// 性判定口）。`count` = 槽位容量（建时定死）。用法：本帧 pack
        /// 之后 `probe.test([(slot, bbox, mvp), ...], camera=cam)` 提交，
        /// 下一帧 `probe.results()` 拿 `[(slot, visible), ...]`。
        #[pymethod]
        fn occlusion_probe(
            &self,
            count: u32,
            vm: &VirtualMachine,
        ) -> PyResult<PyRef<crate::rpy::pygame::render::render::PyOcclusionProbe>> {
            let screen = self.target();
            let probe = screen.occlusion_probe(count);
            Ok(crate::rpy::pygame::render::render::PyOcclusionProbe::new(
                probe,
                self.id.clone(),
            )
            .into_ref(&vm.ctx))
        }

        /// probe() -> [x0, y0, r0, g0, b0, a0, x1, ...]：最近一帧的 7×5
        /// 网格像素采样，扁平 6 元一组（取证口——present 时刻异步快照，
        /// print/合成器截图在 flip-model 下可能拿到陈旧帧，本口读引擎
        /// 真值）。空列表 = 无可用快照（首帧 / web 无 COPY_SRC）。
        #[pymethod]
        fn probe(&self, vm: &VirtualMachine) -> PyObjectRef {
            let items: Vec<PyObjectRef> = self
                .target()
                .readback_probe()
                .into_iter()
                .flat_map(|(x, y, px)| {
                    [
                        vm.ctx.new_int(x as i64).into(),
                        vm.ctx.new_int(y as i64).into(),
                        vm.ctx.new_int(px[0] as i64).into(),
                        vm.ctx.new_int(px[1] as i64).into(),
                        vm.ctx.new_int(px[2] as i64).into(),
                        vm.ctx.new_int(px[3] as i64).into(),
                    ]
                })
                .collect();
            PyObjectRef::from(vm.ctx.new_list(items))
        }

        // /// 全局屏填充（真身 bridge::sf_draw_fill——批次 A 签名）。
        // #[pymethod]
        // fn fill(&self, args: FillArgs, vm: &VirtualMachine) -> PyResult<()> {
        //     bridge::sf_draw_fill(args, vm)
        // }
    }

    // ── Session：绘制会话——唯一绘制入口（无 pygame.draw.*(screen, ...)
    //    兼容形态，架构 §九）。方法签名即 bridge.rs 契约（缺省值/序列整形在
    //    args 层）：
    //    rect(color, rect, width=0) / circle(color, center, radius, width=0)
    //    line(color, start, end, width=1) / polygon(color, points, width=0)
    //    fill(color) ──
    #[derive(Debug, PyPayload)]
    #[pyclass(no_attr, module = false, name = "Session", unhashable = true)]
    pub(crate) struct PyScreenSession {
        pub(crate) id: String,
    }

    #[pyclass]
    impl PyScreenSession {
        /// 会话所属窗口的渲染目标（与 [`PyScreen::target`] 同义——会话
        /// 对象只持 id，不持 Screen 引用；per-id 路由一律经此）。
        fn target(&self) -> &'static starfish_pygame::render::Screen {
            starfish_pygame::display::get_screen_id(&self.id)
        }

        #[pymethod]
        fn __enter__(zelf: PyRef<Self>) -> PyRef<Self> {
            zelf
        }

        /// 异常不吞（返回 False 交回宿主壳打印收口）。
        #[pymethod]
        fn __exit__(&self, _exc_info: FuncArgs) -> bool {
            starfish_pygame::render::session::end_screen_id(&self.id);
            false
        }

        /// draw_ui(panel)（feature "gui"）：egui 面板构建 + 会话排程——
        /// "画到哪个目标"由会话对象表达。panel = pygame_gui.UiBase 子类
        /// 实例（OOP 门面，须实现 draw(self, ui)）；每帧一次；落屏在
        /// flip 的叠加阶段（恒在游戏内容之上）。**多窗批次**：目标窗
        /// 由会话 id 决定（尺寸/格式/事件全按本窗——2026-12-09 修）。
        #[cfg(feature = "gui")]
        #[pymethod]
        fn draw_ui(&self, panel: PyObjectRef, vm: &VirtualMachine) -> PyResult<()> {
            crate::rpy::pygame_gui::runtime::draw_ui(vm, panel, &self.id)
        }

        /// draw_debug(renderer, sink)（feature "physics2d"）：rapier 调试
        /// 线会话排程（与 draw_ui 同一渲染行为——会话内调用、恒在游戏
        /// 内容之上）；renderer/sink = pygame_physics 对象。
        #[cfg(feature = "physics2d")]
        #[pymethod]
        fn draw_debug(
            &self,
            renderer: PyRef<crate::rpy::pygame_physics::PyDebugLinesRenderer>,
            sink: PyRef<crate::rpy::pygame_physics::PyLineSink>,
            vm: &VirtualMachine,
        ) -> PyResult<()> {
            crate::rpy::pygame_physics::solid::runtime_2d::draw_debug(renderer, sink, vm)
        }

        /// draw_debug_3d(renderer, sink)（feature "physics3d"）：3D 调试线
        /// 会话排程——look-at 透视相机 + **深度通道**（3D 线管线硬契约）；
        /// renderer/sink = pygame_physics 的 3D 类对象（3D 后缀）。
        #[cfg(feature = "physics3d")]
        #[pymethod]
        fn draw_debug_3d(
            &self,
            renderer: PyRef<crate::rpy::pygame_physics::PyDebugLinesRenderer3D>,
            sink: PyRef<crate::rpy::pygame_physics::PyLineSink3D>,
            vm: &VirtualMachine,
        ) -> PyResult<()> {
            crate::rpy::pygame_physics::solid::runtime_3d::draw_debug_3d(renderer, sink, vm)
        }

        #[pymethod]
        fn fill(&self, args: FillArgs, _vm: &VirtualMachine) -> PyResult<()> {
            // 多窗批次（2026-12-09）：曾恒取 display::get_screen()（主窗），
            // 非主窗 with 块里的 fill 会画进主窗 batch（panel 实测
            // pack verts=0、present 只发清屏、probe 全黑）。一律走
            // self.target()——单窗下与 get_screen() 等价，多窗下按 id 路由。
            self.target().fill(args.color.0);
            Ok(())
        }

        /// blit_area(src, dest, area, color=None)：UV 子区域贴图
        /// （with_batch push_quad_uv 直通——源面像素坐标子区域一次四边形）
        #[pymethod]
        fn blit_area(&self, args: args::BlitAreaArgs, vm: &VirtualMachine) -> PyResult<()> {
            bridge::with_session(vm, |p| {
                bridge::blit_area(p, &args.src, args.dest, args.area, args.color, vm)
            })?
        }

        /// quad(texture, corners, uvs, color)：任意四角贴图（with_batch
        /// push_quad_corners 直通——角点/uv 各 4 组，uv 归一 0..1）
        #[pymethod]
        fn quad(&self, args: args::QuadCornersArgs, vm: &VirtualMachine) -> PyResult<()> {
            let _ = bridge::with_session(vm, |p| bridge::quad_corners(p, args, vm))?;
            Ok(())
        }

        /// vertices(topo, points, color)：原始顶点入批（逃逸舱——topo
        /// "triangles"/"lines"；points = [(x, y), ...]；z=0、uv 中心、统一色）
        #[pymethod]
        fn vertices(&self, args: args::VerticesArgs, vm: &VirtualMachine) -> PyResult<()> {
            bridge::with_session(vm, |p| bridge::vertices(p, &args, vm))?
        }

        /// geometry(kind, points, indices, color)：索引几何入批
        ///（kind "filled"/"line"；indices 空 = 逐 3 顶点一切三角；
        /// push_geometry 内做 GLES 兼容退化四边形展开）
        #[pymethod]
        fn geometry(&self, args: args::GeometryArgs, vm: &VirtualMachine) -> PyResult<()> {
            bridge::with_session(vm, |p| bridge::geometry(p, &args, vm))?
        }
    }

    // FillArgs 从 args 层引入（本 mod 内 pymethod 用）
    use args::FillArgs;

    // ── Color：颜色类型（批次三十九，替代旧 fn Color 函数——starfish
    //    pygame::color::Color 直通句柄；payload = Cell<Color>（Copy，
    //    内部可变性同款模式）。SfColor 有 downcast 分支（Color 实例直接作
    //    颜色参数））──
    #[pyattr]
    #[pyclass(name = "Color", unhashable = true)]
    #[derive(Debug, PyPayload)]
    pub struct PyColor(pub(crate) Cell<starfish_pygame::color::Color>);

    impl PyColor {
        /// 直通句柄读取（args::SfColor 直通分支用）
        pub(crate) fn get(&self) -> EngineColor {
            self.0.get()
        }
    }

    #[pyclass(with(Constructor, Comparable, Representable))]
    impl PyColor {
        #[pygetset]
        fn r(&self) -> u8 {
            self.0.get().r
        }
        #[pygetset(setter)]
        fn set_r(&self, v: u8) {
            let mut c = self.0.get();
            c.update(v, c.g, c.b, c.a);
            self.0.set(c);
        }
        #[pygetset]
        fn g(&self) -> u8 {
            self.0.get().g
        }
        #[pygetset(setter)]
        fn set_g(&self, v: u8) {
            let mut c = self.0.get();
            c.update(c.r, v, c.b, c.a);
            self.0.set(c);
        }
        #[pygetset]
        fn b(&self) -> u8 {
            self.0.get().b
        }
        #[pygetset(setter)]
        fn set_b(&self, v: u8) {
            let mut c = self.0.get();
            c.update(c.r, c.g, v, c.a);
            self.0.set(c);
        }
        #[pygetset]
        fn a(&self) -> u8 {
            self.0.get().a
        }
        #[pygetset(setter)]
        fn set_a(&self, v: u8) {
            let mut c = self.0.get();
            c.update(c.r, c.g, c.b, v);
            self.0.set(c);
        }

        /// 归一化 0.0..1.0 四元组（pygame 惯例）
        #[pymethod]
        fn normalize(&self) -> (f32, f32, f32, f32) {
            self.0.get().normalize()
        }

        /// 预乘 alpha（返回新 Color）
        #[pymethod]
        fn premul_alpha(&self, vm: &VirtualMachine) -> PyRef<Self> {
            Self(Cell::new(self.0.get().premul_alpha())).into_ref(&vm.ctx)
        }

        /// 线性插值（返回新 Color）
        #[pymethod]
        fn lerp(&self, other: PyRef<Self>, amount: f32, vm: &VirtualMachine) -> PyRef<Self> {
            Self(Cell::new(self.0.get().lerp(&other.0.get(), amount))).into_ref(&vm.ctx)
        }

        /// 灰度化（返回新 Color）
        #[pymethod]
        fn grayscale(&self, vm: &VirtualMachine) -> PyRef<Self> {
            Self(Cell::new(self.0.get().grayscale())).into_ref(&vm.ctx)
        }

        /// 反色（返回新 Color）
        #[pymethod]
        fn invert(&self, vm: &VirtualMachine) -> PyRef<Self> {
            Self(Cell::new(self.0.get().invert())).into_ref(&vm.ctx)
        }

        /// 伽马校正（返回新 Color）
        #[pymethod]
        fn correct_gamma(&self, gamma: f32, vm: &VirtualMachine) -> PyRef<Self> {
            Self(Cell::new(self.0.get().correct_gamma(gamma))).into_ref(&vm.ctx)
        }
        /// update(r, g, b, a)：原地更新四分量
        #[pymethod]
        fn update(&self, r: u8, g: u8, b: u8, a: u8) {
            let mut c = self.0.get();
            c.update(r, g, b, a);
            self.0.set(c);
        }

        /// cmy -> (c, m, y)：青/品红/黄（0..1 减色三元组）
        #[pygetset]
        fn cmy(&self) -> (f32, f32, f32) {
            let mut c = self.0.get();
            let r = c.cmy();
            self.0.set(c);
            r
        }

        /// hsva -> (h, s, v, a)：色相/饱和/明度（h 0..360，余 0..1）
        #[pygetset]
        fn hsva(&self) -> (f32, f32, f32, f32) {
            let mut c = self.0.get();
            let r = c.hsva();
            self.0.set(c);
            r
        }

        /// hsla -> (h, s, l, a)：色相/饱和/亮度
        #[pygetset]
        fn hsla(&self) -> (f32, f32, f32, f32) {
            let mut c = self.0.get();
            let r = c.hsla();
            self.0.set(c);
            r
        }

        /// i1i2i3 -> (i1, i2, i3)：Ohta 色空间分解
        #[pygetset]
        fn i1i2i3(&self) -> (f32, f32, f32) {
            let mut c = self.0.get();
            let r = c.i1i2i3();
            self.0.set(c);
            r
        }

        /// set_length(len)：3 = RGB / 4 = RGBA（元组化长度语义）
        #[pymethod]
        fn set_length(&self, len: usize) {
            let mut c = self.0.get();
            c.set_length(len);
            self.0.set(c);
        }

        /// contains(value)：分量包含判定（len 语义辅助）
        #[pymethod]
        fn contains(&self, value: u8) -> bool {
            self.0.get().contains(value)
        }
    }

    impl Constructor for PyColor {
        type Args = FuncArgs;

        fn py_new(
            _cls: &Py<PyType>,
            args: Self::Args,
            vm: &VirtualMachine,
        ) -> PyResult<Self> {
            // 构造形态：Color() / Color(r,g,b) / Color(r,g,b,a) /
            // Color((r,g,b[,a])) / Color("name") / Color(Color)（拷贝）
            let c = match args.args.len() {
                0 => EngineColor::rgb(0, 0, 0),
                1 => {
                    let o = &args.args[0];
                    if let Some(s) = o.downcast_ref::<PyStr>() {
                        let name = s
                            .to_str()
                            .ok_or_else(|| vm.new_value_error("色彩名含非 UTF-8 字符"))?;
                        EngineColor::from_name(name).ok_or_else(|| {
                            vm.new_value_error(format!("未知色彩名：{name:?}"))
                        })?
                    } else if let Some(cc) = o.downcast_ref::<PyColor>() {
                        cc.0.get()
                    } else {
                        let SfColor(rgba) = SfColor::try_from_object(vm, o.clone())?;
                        EngineColor::new(rgba[0], rgba[1], rgba[2], rgba[3])
                    }
                }
                3 => {
                    let (r, g, b) = (
                        u8_of(&args.args[0], vm)?,
                        u8_of(&args.args[1], vm)?,
                        u8_of(&args.args[2], vm)?,
                    );
                    EngineColor::rgb(r, g, b)
                }
                4 => {
                    let (r, g, b, a) = (
                        u8_of(&args.args[0], vm)?,
                        u8_of(&args.args[1], vm)?,
                        u8_of(&args.args[2], vm)?,
                        u8_of(&args.args[3], vm)?,
                    );
                    EngineColor::new(r, g, b, a)
                }
                n => {
                    return Err(vm.new_type_error(format!(
                        "Color 构造须 0/1/3/4 参，实际 {n} 参"
                    )))
                }
            };
            Ok(Self(Cell::new(c)))
        }
    }

    impl Comparable for PyColor {
        fn cmp(
            zelf: &Py<Self>,
            other: &PyObject,
            op: PyComparisonOp,
            vm: &VirtualMachine,
        ) -> PyResult<PyComparisonValue> {
            if op != PyComparisonOp::Eq {
                return Ok(PyComparisonValue::NotImplemented);
            }
            let c = zelf.0.get();
            // Color == Color
            if let Some(o) = other.downcast_ref::<PyColor>() {
                return Ok(PyComparisonValue::Implemented(c == o.0.get()));
            }
            // Color == (r,g,b[,a])（兼容旧 fn Color 的元组契约）
            if let Some(t) = other.downcast_ref::<rustpython_vm::builtins::PyTuple>() {
                let items = t.as_slice();
                let eq = match items.len() {
                    3 => {
                        c.r as i32 == int_of(&items[0], vm)
                            && c.g as i32 == int_of(&items[1], vm)
                            && c.b as i32 == int_of(&items[2], vm)
                    }
                    4 => {
                        c.r as i32 == int_of(&items[0], vm)
                            && c.g as i32 == int_of(&items[1], vm)
                            && c.b as i32 == int_of(&items[2], vm)
                            && c.a as i32 == int_of(&items[3], vm)
                    }
                    _ => false,
                };
                return Ok(PyComparisonValue::Implemented(eq));
            }
            Ok(PyComparisonValue::NotImplemented)
        }
    }

    impl Representable for PyColor {
        fn repr(zelf: &Py<Self>, vm: &VirtualMachine) -> PyResult<PyRef<PyStr>> {
            let c = zelf.0.get();
            Ok(vm.ctx.new_str(format!("Color({}, {}, {}, {})", c.r, c.g, c.b, c.a)))
        }
    }

    /// 对象 → u8 通道值（越界报错）
    fn u8_of(o: &PyObjectRef, vm: &VirtualMachine) -> PyResult<u8> {
        let i = i32::try_from_object(vm, o.clone())
            .map_err(|_| vm.new_type_error("颜色分量须为整数"))?;
        if !(0..=255).contains(&i) {
            return Err(vm.new_type_error(format!("颜色分量越界（0..=255）：{i}")));
        }
        Ok(i as u8)
    }

    /// tuple 元素 → i32（Comparable 用；失败 = 0，仅比较语义）
    fn int_of(o: &PyObjectRef, vm: &VirtualMachine) -> i32 {
        i32::try_from_object(vm, o.clone()).unwrap_or(0)
    }
    /// 占位（引擎收口由宿主壳完成）。
    #[pyfunction]
    fn quit() {}
    // ── targets：MRT 会话（`with pygame.targets([a, b]) as t:`——一次
    //    pass 镜像写 N≥2 目标；兼容层模块架构 §3.1 预言形态落地）────
    // 方法面 = 会话绘制核心集（fill/rect/circle/line/polygon/ellipse/
    // arc/blit）；目标 Arc 由 bridge 保活至 __exit__（render_targets_arc
    // 契约）。块内绘制经 with_mrt_session 路由。
    /// pygame.targets(surfaces) -> TargetsSession：MRT 会话入口
    /// （N≥2 个 Surface 一次 pass 镜像写入）。
    #[allow(non_snake_case)]
    #[pyfunction]
    fn targets(surfaces: Vec<PyRef<PySurface>>) -> PyTargetsSession {
        PyTargetsSession {
            surfaces: surfaces.into_iter().map(|s| s.surface.clone()).collect(),
        }
    }

    #[derive(PyPayload)]
    #[pyclass(no_attr, module = false, name = "TargetsSession", unhashable = true)]
    pub(crate) struct PyTargetsSession {
        pub(crate) surfaces: Vec<std::sync::Arc<SfSurface>>,
    }

    impl std::fmt::Debug for PyTargetsSession {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str(&format!("TargetsSession(×{} 目标)", self.surfaces.len()))
        }
    }

    #[pyclass]
    impl PyTargetsSession {
        #[pymethod]
        fn __enter__(zelf: PyRef<Self>) -> PyRef<Self> {
            starfish_pygame::render::session::begin_targets(&zelf.surfaces);
            zelf
        }

        /// 异常不吞（返回 False 交回宿主壳打印收口）。
        #[pymethod]
        fn __exit__(&self, _exc_info: FuncArgs) -> bool {
            starfish_pygame::render::session::end_targets();
            false
        }

        #[pymethod]
        fn fill(&self, args: args::FillArgs, vm: &VirtualMachine) -> PyResult<()> {
            let rgba = args.color.0;
            bridge::with_mrt_session(vm, |p| {
                
                p.fill(rgba);
            })
        }







        /// draw_surface(src)：Surface 贴入 MRT 会话（位置/变换由会话
        /// set_transform/set_pos 承载——渲染统一 draw 面）。



        /// blit_area(src, dest, area, color=None)：UV 子区域贴图
        /// （with_batch push_quad_uv 直通）。
        #[pymethod]
        fn blit_area(&self, args: args::BlitAreaArgs, vm: &VirtualMachine) -> PyResult<()> {
            bridge::with_mrt_session(vm, |p| {
                bridge::blit_area(p, &args.src, args.dest, args.area, args.color, vm)
            })?
        }

        /// quad(texture, corners, uvs, color)：任意四角贴图（with_batch
        /// push_quad_corners 直通）。
        #[pymethod]
        fn quad(&self, args: args::QuadCornersArgs, vm: &VirtualMachine) -> PyResult<()> {
            let _ = bridge::with_mrt_session(vm, |p| bridge::quad_corners(p, args, vm))?;
            Ok(())
        }
    }
}

//
// 子模块挂载序定约（registry）：**event 先于 key**——key 的 K_* 钩子
// 取 PyKey 的 static type（event 的 `__init_attributes` 里创建）。


pub(crate) mod display;
pub(crate) mod event;
pub(crate) mod font;
pub(crate) mod gamepad;
pub(crate) mod gfxdraw;
pub(crate) mod image;
pub(crate) mod io;
pub(crate) mod key;
pub(crate) mod mask;
pub(crate) mod math;
pub(crate) mod mixer;
pub(crate) mod mouse;
pub(crate) mod net;
pub(crate) mod permission;
pub(crate) mod parse;
pub(crate) mod ds;
pub(crate) mod codec;
pub(crate) mod random;
pub(crate) mod render;
pub(crate) mod sndarray;
pub(crate) mod sprite;
pub(crate) mod time;
pub(crate) mod touch;
pub(crate) mod transform;
pub(crate) mod version;
pub(crate) mod video;
