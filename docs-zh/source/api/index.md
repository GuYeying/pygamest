# API

```{note}
📌 **API 文档全量铺开完成**——``pygame.*`` 21 子模块 + 顶层独立模块
``pygame_gui``（egui 即时 GUI）/ ``pygame_physics``（rapier 米制物理）
全部对照绑定源成文。
```

**<span class="c-func">分类着色图例</span>**

API 页的成员标题按类别**着色 + 同色淡调底线**；标题缩进即层级
（分类 → 类型 → 成员）。

| 标记 | 类别 | 说明 |
|---|---|---|
| <span class="c-const">常量</span> | 石墨灰 | 模块级常量（`QUIT`、`K_a`、`KMOD_SHIFT`…）|
| <span class="c-func">函数</span> | Rust 橙 | 模块函数与普通方法（`get()`、`get_pressed()`…）|
| <span class="c-class">类</span> | 焦橙棕 | 类（`Event`、`Key`…）|
| <span class="c-magic">魔术方法</span> | 紫 | `__init__` / `__repr__` / `__eq__` 等 |
| <span class="c-attr">属性</span> | 深青 | 实例属性 / 字段（`Event.type`、`Event.key`…）|
| <span class="tag async">async</span> | 异步叠加 | async 是**修饰符**非类别——虚线紫框叠加在任意类别上；三线资源加载统一 `await pygame.image.load()` / `mixer.load` / `font.load` + `load_from_bytes` 同步形态 |

```{toctree}
:maxdepth: 1

pygame <pygame>
pygame_gui <pygame_gui>
pygame_physics <pygame_physics>
pygame_spine <pygame_spine>
pygame_ozz <pygame_ozz>
pygame_live2d <pygame_live2d>
pygame_voxel <pygame_voxel>
pygame_tilemap <pygame_tilemap>
pygame_wallopino <pygame_wallopino>
pygame_modelparse <pygame_modelparse>
```
