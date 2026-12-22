# gitcheck

遍历指定目录下的所有 Git 仓库，汇总每个仓库的提交与推送状态。

## 用法

```sh
gitcheck [OPTIONS] [DIR]
```

`DIR` 默认为当前目录。若 `DIR` 本身是 Git 仓库，只检查它；否则递归查找其下所有仓库（遇到仓库后不再向下深入）。

### 选项

| 选项 | 说明 |
|---|---|
| `-r, --remote` | 通过 `git ls-remote` 实时比对远端分支，并检查所有本地分支是否已推送（需要网络） |
| `-f, --fetch` | 先对每个仓库执行 `git fetch --prune`，使用最新的远端跟踪引用 |
| `--width N` | 强制按 `N` 列输出（最小 `20`），同时支持 `--width=N`；默认在终端下从 `COLUMNS` 或终端宽度探测，非终端输出不受宽度限制 |
| `-h, --help` | 显示帮助 |
| `-V, --version` | 显示版本 |

默认模式离线运行，推送状态基于本地缓存的远端跟踪引用（`@{u}`）与 `ahead/behind` 计数；远端状态可能不是最新的。需要确认远端真实状态时加 `--remote`。

## 输出

表格包含五列：

- `REPO`：相对扫描根目录的仓库路径
- `BRANCH`：当前分支；分离头指针显示为 `(detached <sha>)`
- `COMMITTED`：工作区干净为 `yes`；否则显示 `no (staged=… unstaged=… untracked=… conflicts=…)`
- `PUSHED`：与远端一致为 `yes`；否则显示原因（`no (ahead N)`、`no (behind N)`、`no (diverged)`、`no (no remote)`、`no (no upstream)`、`no (branch missing)`、`no (differs)`、`? (…)`）
- `DETAIL`：远端地址（已去除凭据）、上游分支、HEAD 短哈希、备注与分支警告，以 `; ` 分隔

表格下方输出摘要，包含仓库数量、干净且已同步数量、未提交与未推送数量、非 Git 目录数量；存在改动时还会给出工作区改动合计（staged/unstaged/untracked/conflicts）与推送状态分布，以及 `Uncommitted`、`Not fully pushed` 仓库列表。

所有输出保持单行，不换行：

- 宽度足够时显示完整五列表格
- 宽度不足时 `DETAIL` 只保留警告、失败信息和远端地址（省略 `upstream` 与 `HEAD` 元数据），仍放不下则截断并加省略号
- 如果连精简后的 `DETAIL` 也放不下，则隐藏 `DETAIL` 列，只保留四列核心状态；仓库路径与分支过长时使用省略号
- 极窄宽度下退化为每个仓库一条紧凑单行记录
- 摘要与列表同样单行显示，超出宽度时直接截断并加省略号

颜色在终端下自动启用；输出被管道或重定向、`TERM=dumb`、或设置 `NO_COLOR` 时自动关闭。

退出码：

- `0`：所有仓库都干净且已同步
- `1`：存在未提交改动、未同步分支或分支警告
- `2`：参数无效或目标目录无效

## 示例

```sh
gitcheck
gitcheck ~/Documents/workspace
gitcheck --help
gitcheck --version
gitcheck --remote ~/Documents/workspace
gitcheck --fetch ~/Documents/workspace
gitcheck --remote --fetch .
gitcheck --width 60 ~/Documents/workspace
gitcheck --width=40 ~/Documents/workspace
gitcheck ~/Documents/workspace > report.txt
NO_COLOR=1 gitcheck ~/Documents/workspace | less
```
