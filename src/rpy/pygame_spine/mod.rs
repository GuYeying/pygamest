//! pygame_spine —— Spine 2D 骨骼动画绑定（阶段 4；独立顶层 Python 模块
//! ——pygame_gui / pygame_physics 同范式：`import pygame_spine` 直达）。
//!
//! 接口风格定约：**上游词汇原生化**（Spine 惯例 SkeletonData /
//! Skeleton / AnimationState 三件套；不 pygame 化）。数据流：
//! `load_json / load_binary / demo_skeleton` → `Skeleton(data)` →
//! `AnimationState`（set_animation / update / apply）→ `render_commands`
//! （RenderCommand 流——positions/uvs/triangles/page 透传，引擎侧带贴图
//! mesh draw 面落地后接 GPU；v1 为数据面出口）。
//!
//! 坐标系：Spine 原生 y 向上（与引擎中心系同构——零换算直出）。
#![allow(unused_imports)]
use rustpython_derive::{pymodule, pyclass, FromArgs};
use rustpython_vm::{
    PyObjectRef, Py, PyPayload, PyRef, PyResult, VirtualMachine,
    types::{Constructor, Representable},
    builtins::{PyModule, PyStrRef, PyType},
};
use std::cell::RefCell;
use std::sync::Arc;

#[pymodule(name = "pygame_spine")]
    pub mod pygame_spine {
        use rustpython_derive::{pyclass, FromArgs};
        use rustpython_vm::{
            function::ArgIntoFloat, PyObjectRef, Py, PyPayload, PyRef, PyResult, VirtualMachine,
            types::Constructor, builtins::{PyStrRef, PyType},
        };
        use starfish_pygame;
        use std::cell::RefCell;
        use std::sync::Arc;
        // 内层模块与上游 crate 同名（python 模块名 = crate 名定约）——
        // `::` 全路径别名破名空间冲突（模块内裸 `pygame_spine::` 会解析
        // 到自身）
        use crate::rpy::pygame::render::render::PyArray;
    use ::pygame_spine as sp;

        // ── 类型声明（RP 宏要求 struct 与方法收集块同宿）──────────────

        /// SkeletonData（资产共享面——Arc 底；find_animation 检索动画）
        #[derive(PyPayload)]
        #[pyattr]
        #[pyclass(module = "pygame_spine", name = "SkeletonData", unhashable = true)]
        pub(crate) struct PySpineSkeletonData {
            /// Arc 可内可变（bind_atlas 期 Arc::get_mut 独占改写）
            pub(crate) data: RefCell<Arc<sp::SkeletonData>>,
        }

        impl std::fmt::Debug for PySpineSkeletonData {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(&format!(
                    "SkeletonData(<{} bones, {} animations>)",
                    self.data.borrow().bones.len(),
                    self.data.borrow().animations.len()
                ))
            }
        }

        impl Constructor for PySpineSkeletonData {
            type Args = ();
            fn py_new(
                _cls: &Py<PyType>,
                _args: (),
                vm: &VirtualMachine,
            ) -> PyResult<Self> {
                Err(vm.new_type_error("SkeletonData 不可直呼构造——经 load_json / load_binary / demo_skeleton"))
            }
        }

        /// Skeleton（实例姿态面——骨骼世界变换查询 / 皮肤 / 平移缩放）
        #[derive(PyPayload)]
        #[pyattr]
        #[pyclass(module = "pygame_spine", name = "Skeleton", unhashable = true)]
        pub(crate) struct PySpineSkeleton {
            pub(crate) inner: RefCell<sp::Skeleton>,
            /// 渲染 scratch 复用（chine render_with——每帧免重分配命令缓冲）
            pub(crate) scratch: RefCell<sp::render::RenderScratch>,
        }

        impl std::fmt::Debug for PySpineSkeleton {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("Skeleton(<posed rig>)")
            }
        }

        impl Constructor for PySpineSkeleton {
            type Args = PyRef<PySpineSkeletonData>;
            fn py_new(
                _cls: &Py<PyType>,
                data: PyRef<PySpineSkeletonData>,
                _vm: &VirtualMachine,
            ) -> PyResult<Self> {
                Ok(Self {
                    inner: RefCell::new(sp::Skeleton::new(data.data.borrow().clone())),
                scratch: RefCell::new(sp::render::RenderScratch::new()),
                })
            }
        }

        /// AnimationState（播放状态机——set_animation / update / apply）
        #[derive(PyPayload)]
        #[pyattr]
        #[pyclass(module = "pygame_spine", name = "AnimationState", unhashable = true)]
        pub(crate) struct PySpineState {
            pub(crate) inner: RefCell<sp::AnimationState>,
        }

        impl std::fmt::Debug for PySpineState {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("AnimationState(<tracks>)")
            }
        }

        impl Constructor for PySpineState {
            type Args = ();
            fn py_new(
                _cls: &Py<PyType>,
                _args: (),
                _vm: &VirtualMachine,
            ) -> PyResult<Self> {
                Ok(Self {
                    inner: RefCell::new(sp::AnimationState::new()),
                })
            }
        }

        // ── 模块函数 ─────────────────────────────────────────────

        /// load_json(text) -> SkeletonData：Spine JSON 导入（导出需含骨骼
        /// 数据；动画/atlas 分离文件各自再进）。
        #[pyfunction]
        fn load_json(path: PyStrRef, vm: &VirtualMachine) -> PyResult<PyRef<PySpineSkeletonData>> {
            let p = path
                .to_str()
                .ok_or_else(|| vm.new_value_error("路径含非 UTF-8 字符"))?;
            let bytes = { starfish_pygame::sfx::read_block(p).map_err(|e| format!("io: {e}")) }
                .map_err(|e| vm.new_value_error(format!("Spine JSON 读取失败: {e}")))?;
            let text = String::from_utf8_lossy(&bytes);
            match sp::load::from_json(&text) {
                Ok(data) => Ok(PySpineSkeletonData { data: RefCell::new(Arc::new(data)) }.into_ref(&vm.ctx)),
                Err(e) => Err(vm.new_value_error(format!("Spine JSON 解析失败: {e:?}"))),
            }
        }

        /// load_binary(path) -> SkeletonData：Spine 二进制导入（.skel）——
        /// 路径进对象出（io 在绑定层闭环，Python 零搬运）。
        #[pyfunction]
        fn load_binary(path: PyStrRef, vm: &VirtualMachine) -> PyResult<PyRef<PySpineSkeletonData>> {
            let p = path
                .to_str()
                .ok_or_else(|| vm.new_value_error("路径含非 UTF-8 字符"))?;
            let bytes = { starfish_pygame::sfx::read_block(p).map_err(|e| format!("io: {e}")) }
                .map_err(|e| vm.new_value_error(format!("Spine 二进制读取失败: {e}")))?;
            match sp::binary::from_binary(&bytes) {
                Ok(data) => Ok(PySpineSkeletonData { data: RefCell::new(Arc::new(data)) }.into_ref(&vm.ctx)),
                Err(e) => Err(vm.new_value_error(format!("Spine 二进制解析失败: {e:?}"))),
            }
        }

        /// demo_skeleton() -> SkeletonData：程序化三骨链（root→arm→hand，
        /// 偏移 50/40——零资产测试链）。
        #[pyfunction]
        fn demo_skeleton(vm: &VirtualMachine) -> PyRef<PySpineSkeletonData> {
            PySpineSkeletonData {
                data: RefCell::new(sp::demo_skeleton()),
            }
            .into_ref(&vm.ctx)
        }

        #[pyclass(with(Constructor))]
        impl PySpineSkeletonData {
            /// find_animation(name) -> Animation | None（经
            /// AnimationState.set_animation 播放）。
            #[pymethod]
            fn find_animation(
                zelf: PyRef<Self>,
                name: PyStrRef,
                vm: &VirtualMachine,
            ) -> PyResult<Option<PyObjectRef>> {
                let t = name
                    .to_str()
                    .ok_or_else(|| vm.new_value_error("文本含非 UTF-8 字符"))?;
                Ok(zelf
                    .data
                    .borrow()
                    .animations
                    .iter()
                    .find(|a| a.name() == t)
                    .cloned()
                    .map(|a| PySpineAnimation(a).into_ref(&vm.ctx).into()))
            }

            /// bone_count() -> int：骨骼数。
            #[pymethod]
            fn bone_count(&self) -> usize {
                self.data.borrow().bones.len()
            }

            /// bone_name(i) -> str：骨骼名。
            #[pymethod]
            fn bone_name(&self, i: usize, vm: &VirtualMachine) -> PyResult<String> {
                self.data.borrow().bones.get(i).map(|b| b.name.clone()).ok_or_else(|| {
                    vm.new_value_error(format!("骨骼索引越界: {i}"))
                })
            }
        }

        /// Animation（find_animation 产物——set_animation 直入状态机）。
        #[derive(PyPayload)]
        #[pyattr]
        #[pyclass(module = "pygame_spine", name = "Animation", unhashable = true)]
        pub(crate) struct PySpineAnimation(pub(crate) Arc<sp::Animation>);

        impl std::fmt::Debug for PySpineAnimation {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("Animation(<timelines>)")
            }
        }

        #[pyclass]
        impl PySpineAnimation {
            /// duration() -> float：动画时长（秒）。
            #[pymethod]
            fn duration(&self) -> f32 {
                self.0.duration()
            }

            /// name() -> str：动画名。
            #[pymethod]
            fn name(&self, vm: &VirtualMachine) -> PyResult<String> {
                Ok(self.0.name().to_owned())
            }
        }

        /// 渲染命令流：整帧数据是四条 Array，命令只是区间（`at(i)` 再给
        /// 逐命令视图——切片，零拷贝）。
        #[derive(PyPayload)]
        #[pyattr]
        #[pyclass(module = "pygame_spine", name = "RenderCommands", unhashable = true)]
        pub(crate) struct PySpineCommands {
            /// f32：每顶点 pos2+uv2 交错（ac.mesh 直喂）
            pub(crate) vertices: PyObjectRef,
            /// u16：全帧索引，已按顶点基址重编号
            pub(crate) indices: PyObjectRef,
            /// u32 × 5/命令：vertex_start（交错 float 下标）/ vertex_count /
            /// index_start / index_count / page
            pub(crate) ranges: PyObjectRef,
            /// f32 × 4/命令：rgba
            pub(crate) colors: PyObjectRef,
            pub(crate) count: usize,
        }

        impl std::fmt::Debug for PySpineCommands {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                write!(f, "RenderCommands({} 条)", self.count)
            }
        }

        #[pyclass]
        impl PySpineCommands {
            /// count() -> int：命令条数。
            #[pymethod]
            fn count(&self) -> usize {
                self.count
            }

            /// vertices() -> Array：整帧 pos2+uv2 交错流。
            #[pymethod]
            fn vertices(&self) -> PyObjectRef {
                self.vertices.clone()
            }

            /// indices() -> Array：整帧 u16 索引（基址已并）。
            #[pymethod]
            fn indices(&self) -> PyObjectRef {
                self.indices.clone()
            }

            /// ranges() -> Array：u32 区间表，每条 5 项。
            #[pymethod]
            fn ranges(&self) -> PyObjectRef {
                self.ranges.clone()
            }

            /// colors() -> Array：f32 rgba，每条 4 项。
            #[pymethod]
            fn colors(&self) -> PyObjectRef {
                self.colors.clone()
            }

            /// at(i) -> dict：第 i 条命令（page/color/区间 + 两条视图）。
            #[pymethod]
            fn at(&self, i: usize, vm: &VirtualMachine) -> PyResult<PyObjectRef> {
                if i >= self.count {
                    return Err(vm.new_index_error(format!(
                        "命令下标 {i} 越界（共 {} 条）",
                        self.count
                    )));
                }
                let ranges = self
                    .ranges
                    .downcast_ref::<PyArray>()
                    .ok_or_else(|| vm.new_runtime_error("ranges 不是 Array".to_string()))?;
                let colors = self
                    .colors
                    .downcast_ref::<PyArray>()
                    .ok_or_else(|| vm.new_runtime_error("colors 不是 Array".to_string()))?;
                let vertices = self
                    .vertices
                    .downcast_ref::<PyArray>()
                    .ok_or_else(|| vm.new_runtime_error("vertices 不是 Array".to_string()))?;
                let indices = self
                    .indices
                    .downcast_ref::<PyArray>()
                    .ok_or_else(|| vm.new_runtime_error("indices 不是 Array".to_string()))?;

                let vstart = ranges.u32_at(i * 5) as usize;
                let vcount = ranges.u32_at(i * 5 + 1) as usize;
                let istart = ranges.u32_at(i * 5 + 2) as usize;
                let icount = ranges.u32_at(i * 5 + 3) as usize;
                let page = ranges.u32_at(i * 5 + 4);
                let c: Vec<f64> = (0..4)
                    .map(|k| colors.f32_at(i * 4 + k) as f64)
                    .collect();

                let d = vm.ctx.new_dict();
                let set = |k: &str, v: PyObjectRef| -> PyResult<()> {
                    d.set_item(k, v, vm).map_err(|e| {
                        vm.new_runtime_error(format!("RenderCommands.at.{k} 失败: {e:?}"))
                    })
                };
                set("page", vm.ctx.new_int(page as i64).into())?;
                set("color", vm.new_tuple((c[0], c[1], c[2], c[3])).into())?;
                set("vertex_start", vm.ctx.new_int(vstart as i64).into())?;
                set("vertex_count", vm.ctx.new_int(vcount as i64).into())?;
                set("index_start", vm.ctx.new_int(istart as i64).into())?;
                set("index_count", vm.ctx.new_int(icount as i64).into())?;
                set(
                    "vertices",
                    vertices.window(vstart, vcount * 4).into_ref(&vm.ctx).into(),
                )?;
                set(
                    "indices",
                    indices.window(istart, icount).into_ref(&vm.ctx).into(),
                )?;
                Ok(d.into())
            }
        }

        #[pyclass(with(Constructor))]
        impl PySpineSkeleton {
            /// set_skin(name)：激活皮肤（未知名 ValueError）。
            /// ⚠️ 校验覆盖 default 皮肤名（chine find_skin 只查命名
            /// skins 表——default 存独立字段；set_skin 上游语义：未命中
            /// skins 表 = None 槽 = default 皮肤激活，行为正确）。
            #[pymethod]
            fn set_skin(&self, name: PyStrRef, vm: &VirtualMachine) -> PyResult<()> {
                let t = name
                    .to_str()
                    .ok_or_else(|| vm.new_value_error("文本含非 UTF-8 字符"))?;
                // 非法名校验（定约：未知名 ValueError——静默 no-op 会掩盖拼写错误）
                let known = {
                    let sk = self.inner.borrow();
                    let data = sk.data();
                    data.find_skin(t).is_some() || data.default_skin.name == t
                };
                if !known {
                    return Err(vm.new_value_error(format!("皮肤不存在: {t}")));
                }
                self.inner.borrow_mut().set_skin(t);
                Ok(())
            }

            /// update_world_transform()：世界变换解算（pose 变更后、查询
            /// 前调用）。
            #[pymethod]
            fn update_world_transform(&self) {
                self.inner.borrow_mut().update_world_transform();
            }

            /// drain_animation_events() -> [(name, time, int, float, str), ...]：
            /// 排空动画事件（apply 期触发——脚步/受击帧/音频提示的反馈
            /// 通道；事件名与负载数据来自 Spine 导出的动画事件轨道）。
            /// 每帧调用一次，不清也不丢（内部缓冲按步累积，drain 即清）。
            #[pymethod]
            fn drain_animation_events(&self, vm: &VirtualMachine) -> PyResult<PyObjectRef> {
                let mut sk = self.inner.borrow_mut();
                let mut out: Vec<PyObjectRef> = Vec::new();
                for ev in sk.events() {
                    let name: PyObjectRef = vm.ctx.new_str(ev.name.clone()).into();
                    let sval: PyObjectRef = vm.ctx.new_str(ev.string_value.clone()).into();
                    let tup = vm.new_tuple((
                        name,
                        ev.time as f64,
                        ev.int_value as i64,
                        ev.float_value as f64,
                        sval,
                    ));
                    out.push(tup.into());
                }
                sk.clear_events();
                Ok(vm.ctx.new_list(out).into())
            }

            /// bone_world(i) -> (x, y, a, b, c, d)：骨骼世界变换（2×3 仿射
            /// 矩阵 + 世界原点——y 向上，与引擎中心系同构零换算）。
            #[pymethod]
            fn bone_world(&self, i: usize, vm: &VirtualMachine) -> PyResult<(f32, f32, f32, f32, f32, f32)> {
                let sk = self.inner.borrow();
                let b = sk
                    .bone(i)
                    .ok_or_else(|| vm.new_value_error(format!("骨骼索引越界: {i}")))?;
                Ok((b.world_x(), b.world_y(), b.a(), b.b(), b.c(), b.d()))
            }

            /// set_bone_rotation(i, deg)：局部旋转（度；下次
            /// update_world_transform 生效）。
            #[pymethod]
            fn set_bone_rotation(
                &self,
                i: usize,
                deg: ArgIntoFloat,
                vm: &VirtualMachine,
            ) -> PyResult<()> {
                let mut sk = self.inner.borrow_mut();
                match sk.bone_mut(i) {
                    Some(b) => {
                        b.rotation = deg.into_float() as f32;
                        Ok(())
                    }
                    None => Err(vm.new_value_error(format!("骨骼索引越界: {i}"))),
                }
            }

            /// set_position(x, y)：骨架整体平移。
            #[pymethod]
            fn set_position(&self, x: ArgIntoFloat, y: ArgIntoFloat) {
                let mut sk = self.inner.borrow_mut();
                sk.x = x.into_float() as f32;
                sk.y = y.into_float() as f32;
            }

            /// set_scale(sx, sy)：骨架整体缩放（负值翻转）。
            #[pymethod]
            fn set_scale(&self, sx: ArgIntoFloat, sy: ArgIntoFloat) {
                let mut sk = self.inner.borrow_mut();
                sk.scale_x = sx.into_float() as f32;
                sk.scale_y = sy.into_float() as f32;
            }

            /// render_commands() -> RenderCommands：整帧渲染数据。命令只是
            /// 区间：vertices（pos2+uv2 交错 f32）、indices（u16，超过
            /// 65535 顶点时 u32）、ranges（u32×5/条：vertex_start /
            /// vertex_count / index_start / index_count / page）、colors
            ///（f32×4/条 rgba）。逐命令看用 `.at(i)`——那是切片视图。
            #[pymethod]
            fn render_commands(&self, vm: &VirtualMachine) -> PyResult<PyObjectRef> {
                let sk = self.inner.borrow();
                let cmds = sp::render::render(&sk);
                let mut vf: Vec<f32> = Vec::new();
                let mut idx: Vec<u32> = Vec::new();
                let mut ranges: Vec<u32> = Vec::new();
                let mut colors: Vec<f32> = Vec::new();
                for c in cmds.iter() {
                    let base = (vf.len() / 4) as u32;
                    let vstart = vf.len() as u32;
                    let vcount = c.positions.len() as u32;
                    for (i, p) in c.positions.iter().enumerate() {
                        vf.extend_from_slice(&[p.x, p.y, c.uvs[i * 2], c.uvs[i * 2 + 1]]);
                    }
                    let istart = idx.len() as u32;
                    let icount = c.triangles.len() as u32;
                    for t in &c.triangles {
                        idx.push(*t as u32 + base);
                    }
                    ranges.extend_from_slice(&[vstart, vcount, istart, icount, c.page as u32]);
                    colors.extend_from_slice(&[c.color.r, c.color.g, c.color.b, c.color.a]);
                }
                let indices = if vf.len() / 4 <= u16::MAX as usize {
                    let u16s: Vec<u16> = idx.iter().map(|&i| i as u16).collect();
                    PyArray::from_u16(vm, &u16s)
                } else {
                    PyArray::from_u32(vm, &idx)
                };
                Ok(PySpineCommands {
                    vertices: PyArray::from_f32(vm, &vf),
                    indices,
                    ranges: PyArray::from_u32(vm, &ranges),
                    colors: PyArray::from_f32(vm, &colors),
                    count: cmds.len(),
                }
                .into_ref(&vm.ctx)
                .into())
            }
        }

        /// set_animation 收参（looping/time_scale 可省）
        #[derive(FromArgs)]
        pub(crate) struct SetAnimationArgs {
            pub(crate) anim: PyRef<PySpineAnimation>,
            #[pyarg(any, optional)]
            pub(crate) looping: Option<bool>,
            #[pyarg(any, optional)]
            pub(crate) time_scale: Option<ArgIntoFloat>,
        }

        /// queue_animation 收参（looping 可省）
        #[derive(FromArgs)]
        pub(crate) struct QueueAnimationArgs {
            pub(crate) anim: PyRef<PySpineAnimation>,
            #[pyarg(any, optional)]
            pub(crate) looping: Option<bool>,
        }

        /// clear_track 收参（track 可省——缺省 0）
        #[derive(FromArgs)]
        pub(crate) struct ClearTrackArgs {
            #[pyarg(any, optional)]
            pub(crate) track: Option<usize>,
        }

        #[pyclass(with(Constructor))]
        impl PySpineState {
            /// set_animation(anim, looping=True, time_scale=None)：track 0
            /// 设当前动画（环形/单发由 looping 定；time_scale = 播放速度
            /// 倍率——set 时可调，中途调速待上游 track_mut）。
            #[pymethod]
            fn set_animation(&self, args: SetAnimationArgs, _vm: &VirtualMachine) {
                // set_animation 返回 &mut TrackEntry（调 time_scale/alpha
                // 的入口）——guard 须存活到调定完成
                let mut state = self.inner.borrow_mut();
                let entry =
                    state.set_animation(args.anim.0.clone(), args.looping.unwrap_or(true));
                if let Some(ts) = args.time_scale {
                    entry.time_scale = ts.into_float() as f32;
                }
                drop(state);
            }

            /// queue_animation(anim, looping=True)：track 0 排队下一动画
            /// （当前动画与已排队列播完后接续——切换动画的队列形态）。
            #[pymethod]
            fn queue_animation(&self, args: QueueAnimationArgs, _vm: &VirtualMachine) {
                self.inner
                    .borrow_mut()
                    .add_animation(args.anim.0.clone(), args.looping.unwrap_or(true));
            }

            /// clear_track(track=0)：清指定轨道（停止该轨动画）。
            #[pymethod]
            fn clear_track(&self, args: ClearTrackArgs, _vm: &VirtualMachine) {
                self.inner.borrow_mut().clear_track(args.track.unwrap_or(0));
            }

            /// clear()：清全部轨道。
            #[pymethod]
            fn clear(&self) {
                self.inner.borrow_mut().clear();
            }

            /// track_time(track=0) -> float | None：轨道当前时间（秒——
            /// 播放进度查询；空轨 None）。
            #[pymethod]
            fn track_time(
                &self,
                track: rustpython_vm::function::OptionalOption<usize>,
            ) -> Option<f64> {
                // OptionalOption 坑族根修（2026-11-24）——见 pygame/time.rs tick 注
                self.inner
                    .borrow()
                    .track(track.flatten().unwrap_or(0))
                    .map(|t| t.track_time as f64)
            }

            /// update(dt)：推进时间轴（帧循环调用；dt = 秒）。
            #[pymethod]
            fn update(&self, dt: ArgIntoFloat) {
                self.inner.borrow_mut().update(dt.into_float() as f32);
            }

            /// apply(skeleton)：把当前时间轴姿态写进骨架（写后调
            /// skeleton.update_world_transform() 再查询/渲染）。
            #[pymethod]
            fn apply(&self, skeleton: PyRef<PySpineSkeleton>) {
                let mut sk = skeleton.inner.borrow_mut();
                self.inner.borrow_mut().apply(&mut sk);
            }
        }

        /// demo_textured_skeleton() -> SkeletonData：带贴图 region 的
        /// 程序化骨架（三骨链 + body/hand 两方块 slot + default skin
        /// ——零资产渲染 demo 的数据源，page0 纹理由调用方供给）。
        #[pyfunction]
        fn demo_textured_skeleton(vm: &VirtualMachine) -> PyRef<PySpineSkeletonData> {
            PySpineSkeletonData {
                data: RefCell::new(sp::demo_textured_skeleton()),
            }
            .into_ref(&vm.ctx)
        }
        /// load_with_atlas(json_path, atlas_path) -> (SkeletonData, 页数)：
        /// JSON 骨架 + atlas 元数据一体加载并绑定（路径进对象出——io 在
        /// 绑定层闭环；crate 侧完成 page/uv 重映射——Atlas 类型不外露）。
        #[pyfunction]
        fn load_with_atlas(
            json_path: PyStrRef,
            atlas_path: PyStrRef,
            vm: &VirtualMachine,
        ) -> PyResult<(PyRef<PySpineSkeletonData>, usize)> {
            let jp = json_path
                .to_str()
                .ok_or_else(|| vm.new_value_error("路径含非 UTF-8 字符"))?;
            let ap = atlas_path
                .to_str()
                .ok_or_else(|| vm.new_value_error("路径含非 UTF-8 字符"))?;
            let j = { starfish_pygame::sfx::read_block(jp).map(|b| String::from_utf8_lossy(&b).into_owned()).map_err(|e| format!("io: {e}")) }
                .map_err(|e| vm.new_value_error(format!("Spine JSON 读取失败: {e}")))?;
            let a = { starfish_pygame::sfx::read_block(ap).map(|b| String::from_utf8_lossy(&b).into_owned()).map_err(|e| format!("io: {e}")) }
                .map_err(|e| vm.new_value_error(format!("atlas 读取失败: {e}")))?;
            match sp::load_with_atlas(&j, &a) {
                Ok((data, pages)) => Ok((
                    PySpineSkeletonData {
                        data: RefCell::new(data),
                    }
                    .into_ref(&vm.ctx),
                    pages,
                )),
                Err(e) => Err(vm.new_value_error(format!("骨架+atlas 加载失败: {e:?}"))),
            }
        }
    }


pub(crate) use self::pygame_spine::{module_def, PySpineSkeleton};
