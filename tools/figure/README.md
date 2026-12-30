# 16 型小人

Blender 5.2 制作人物和道具。应用只在打开画像时载入本地的 `ui/figure.js`，这个文件已经包含压缩的模型、Three.js 和解码器。手机网页通过 `file://` 运行，不能单独请求 GLB。不支持 WebGL 时，型卡和分享图共用 `ui/figure-stills.js` 的 WebP 备图。

## 重建

在 app 根目录执行。需要 Blender、Node.js、npm 和带 Chromium 的 Python Playwright。日常编译、安装、使用 Beayy 不需要这些建模工具。

```sh
tools/figure/build.sh
blender -b target/figure/Keeper.blend --python-exit-code 1 -P tools/figure/check_rig.py
python3 tools/figure/check.py --write
```

`model.py` 定义几何和材质。`rig.py` 为可编辑的 `target/figure/Keeper.blend` 绑定骨骼，`studio.py` 配置相机和灯光。默认显示捧书站姿。在大纲里切换对应集合的视图和渲染开关，也可以在 Pose 模式下转动关节。手持物与手臂可以分别编辑。编辑后需把改动同步到建模脚本，重新构建会覆盖 target 下的工程。

`bake.py` 把部件按用途合并，将局部遮蔽和颜色烘焙到顶点。中间文件 `keeper.glb` 包含互斥部件，直接打开会看到所有姿势重叠。成品请打开 Blender 工程或应用。`viewer.js` 按型码选取部件，围巾颜色取自项目，睡眠、运动和手机使用控制表情、鞋和手持物。运行时的呼吸和点头只动上身与头的支点，脚底不动。

| 含义 | 部件 |
|---|---|
| 夜、昼 | Moon、Sun |
| 专一、多线 | Read 或 Lift + Drop + Wide + Notes |
| 规律、多变 | Steady、Change |
| 守规矩、随性 | Stand、Step |
| 手机使用较多 | Phone 或 Lift + PhoneR + Wide + Notes |
| 睡眠 | Eyes 或 Sleep |
| 未判定专注方式 | Relax + Drop |

只改交互或打光时可以在已有 GLB 的前提下运行 `tools/figure/build.sh target/figure --viewer-only`。运行 `check.py` 不带 `--write` 只验证，使用 `--chromium` 可以指定本机浏览器路径。带 `--write` 会同步生成备图和 README 中的 16 型总览。
