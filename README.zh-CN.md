# PickZero

[한국어](README.md) | [日本語](README.ja.md) | [简体中文](README.zh-CN.md) | [Español](README.es.md)

> 本文是简体中文摘要版。完整内容和最新信息请查看[韩文版 README](README.md)；如有不一致，以韩文版为准。

PickZero 是一款 Windows 桌面应用（Tauri 2 + TypeScript + Rust），把免费额度、试用额度和本地 AI 放在同一个程序里使用。它会自动判断问题的专业领域，并把问题发送给合适的 AI 服务商。

> 更名说明（0.6.4，2026-12-18）：为避免与现有的 freeaihub.org 服务冲突，产品名已由 FreeAIHub 改为 PickZero。为保持兼容性，Tauri identifier `com.freeaihub.app`、keyring 服务名 `FreeAIHub`、`freeaihub.db` 等内部标识符保持不变，否则现有用户的密钥和数据可能丢失。

## ⚠️ 计费说明（请务必阅读）

- 本程序**不保证免费使用。** 虽然有成本防护，只放行各服务商精确匹配白名单中的模型，但**已绑定付款方式的账户，在超出免费额度或服务商政策变更时，仍可能被实际收费。**
- 程序**无法查看**你的账户付款状态（是否绑定付款方式、余额、上限设置）。注册密钥时，必须勾选确认“未绑定付款方式”或“已亲自确认计费上限与提醒设置”，否则无法保存。
- 两个有条件服务商（**Cerebras**——可能需要绑定付款方式；**custom**——由用户自行指定的端点）没有免费保证，因此不参与自动切换，只能用于手动并行对比和服务商测试。
- 各服务商的免费额度和政策会随时变化。请亲自查看各服务商官方的价格与额度页面；如有可能，在服务商控制台设置用量上限和计费提醒。

## 主要功能

- **整合 11 家服务商**：Gemini、Groq、OpenRouter、Cloudflare、NVIDIA、SambaNova、GLM（Z.ai）、Cohere、Cerebras（有条件）、Ollama（本地）、custom（有条件）。各家的 API 密钥可在一处注册和管理。
- **自动判断 24 个领域**：图像·3D 提示词、图像理解、修复 Bug、代码审查、代码讲解、代码生成、开发日志、博客文章、会议·对话整理、文档摘要、价格·额度查询、比较·推荐、事实调查、表格·数据处理、数学·计算、翻译、游戏内容、游戏策划、润色·校对、创作·故事、多步骤计划、快速短答、知识问答、日常对话。
- **自动切换**：所选服务商因额度用尽或出错而不可用时，自动转到下一家候选服务商（有条件服务商除外）。
- **并行对比**：把同一个问题发给多家服务商，并排比较回答。
- **流式响应**，并支持保留上下文的追问。
- **成本防护**：只允许调用各服务商精确匹配白名单中的模型，拦截绕过到付费模型的做法（例如滥用前缀或 `:free` 标记）。有自动计费风险的服务商会在界面上以徽标和警告标示。
- **自动检测本地 Ollama**：检测 `127.0.0.1:11434` 上的本地 Ollama，可使用已安装的本地模型；云端模型会被拦截。
- **密钥保管**：API 密钥保存在操作系统凭据存储（Windows Credential Manager）中，界面只显示末尾 4 位。路由记录不保存问题正文和密钥原文。
- **模拟（mock）模式**：没有真实 API 密钥也能用模拟响应查看界面、领域判断、自动切换和对比流程（开发者模式）。
- **Agent Skills 本地技能**：可以渐进式披露的方式附带本地 `SKILL.md` 发送（不执行脚本）。

## 下载与安装现状

- **目前没有下载渠道。** 本仓库尚无 GitHub Release。当前源码版本为 **0.6.5**，Windows x64 的 NSIS 安装包（`PickZero_0.6.5_x64-setup.exe`）虽已构建，但在 Release 发布前没有可下载的渠道。旧名 FreeAIHub 的 0.6.3 及更早版本安装包也从未通过 Release 公开，无法从本仓库获取。在 Release 公开之前，需要按下面的步骤自行构建。
- **0.6.5 变更**：分类与路由预览也采用与发送相同的 100,000 字问题上限，并使附件正文无法伪造附件分隔符。首页问题草稿在切换画面后仍保留，但仅限本次运行期间（不保存到磁盘）；历史记录画面新增搜索和 Markdown 导出（仅生成本地文件）。
- 安装包**未签名**，Windows SmartScreen 可能弹出警告。目前没有自动更新。
- 安装包内附带分类第三层（Transformer 嵌入）所需的模型、tokenizer 和 onnxruntime。若模型文件缺失或损坏，只有第三层会停用，第一、二层（关键词与原型相似度）仍可继续工作。
- 在 Windows 真机上的安装与运行、真实 API 密钥调用、密钥保存的实际表现尚未验证（未确认）。
- 本公开版是文本快照，不包含界面截图等二进制文件。截图并非 Windows 真机画面，而是用无头 Chrome 渲染前端构建产物的**模拟预览**（数据也是模拟值）。详情见 [`app/screenshots/README.md`](app/screenshots/README.md)。

## 从源码构建

需要：Rust（稳定版）、Node.js、[Tauri 2 前置条件](https://v2.tauri.app/start/prerequisites/)（Windows 上需要 WebView2 和 MSVC 构建工具）。

```bash
# 1. 重新生成图标（公开版必需：其中不含图标二进制文件，
#    须在构建命令之前运行。需要 Pillow：pip install Pillow）
python3 app/tools/generate_icon.py

# 2. 构建前端
cd app/src
npm install
npm run build
cd ../..

# 3. 获取嵌入资源（下载模型、tokenizer、onnxruntime 并校验哈希，
#    同时获取 VC++ 运行时 DLL；--with-vc 必不可少）
bash app/tools/fetch_embed_assets.sh --with-vc

# 4. 构建 Windows 应用（NSIS 安装包）
cd app
cargo tauri build --bundles nsis
```

- 在 Linux 上只能构建和测试 Rust 核心（`cargo test`）。`prototype_embeddings.bin` 的获取与重新生成、Windows 安装包的交叉构建步骤和注意事项见[韩文版 README](README.md)与 [`app/README.md`](app/README.md)。
- IPC 契约的唯一依据是 [`app/CONTRACT.md`](app/CONTRACT.md)。

## 分类准确率 96.2% 的依据

领域自动判断的准确率按以下流程测得。为不夸大数字，这里同时记录未达标的历史。

- **合格线**：在从未见过的盲测留出题上，Top1 不低于 90%，Top3 不低于 97%。
- **留出集 10**（冻结后 96 道盲测题中通过相似度门控的 82 道）：Top1 73/82（89.0%）、Top3 78/82（95.1%），**未达合格线**，因此降级为开发集。
- 此后不查看留出集 10 的题目，仅用降级集交叉验证改进并冻结分类器，再用**留出集 11**（96 道盲测题中通过门控的 79 道）判定：**Top1 76/79（96.2%）、Top3 77/79（97.5%），通过合格线**。
- 分类器为三层结构：① 关键词与规则 ② 原型相似度 ③ Transformer 嵌入（`ibm-granite/granite-embedding-97m-multilingual-r2`，Apache-2.0）加线性探针组合头。
- 注意：样本只有 79 道题，置信区间较宽，实际使用中的问题分布也可能不同。96.2% 是上述流程下的测量值，不是对所有问题的保证值。
- 为保护盲测价值，评估题和留出题未包含在本公开版中，因此无法在本公开版中复现上述准确率数字；这些数字是在包含题目的内部代码树中测得的记录。

## 参与贡献与安全

- 贡献方式：[`CONTRIBUTING.md`](CONTRIBUTING.md)
- 报告安全漏洞：[`SECURITY.md`](SECURITY.md)（不要在公开 Issue 中贴出密钥或个人信息）
- 行为准则：[`CODE_OF_CONDUCT.md`](CODE_OF_CONDUCT.md)

## 许可证

本项目自有代码以 [MIT 许可证](LICENSE) 发布。

随附和使用的第三方组件遵循各自的许可证：嵌入模型与 tokenizer 为 Apache-2.0，onnxruntime 为 MIT，声明见安装目录的 `licenses/` 与 [`app/src-tauri/licenses/MODEL_NOTICE.md`](app/src-tauri/licenses/MODEL_NOTICE.md)。各 AI 服务商的服务使用遵循其各自条款。
