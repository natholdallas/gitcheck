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
| `-h, --help` | 显示帮助 |
| `-V, --version` | 显示版本 |

默认模式离线运行，推送状态基于本地缓存的远端跟踪引用（`@{u}`）与 `ahead/behind` 计数；远端状态可能不是最新的。需要确认远端真实状态时加 `--remote`。

## 输出

- `COMMITTED`：工作区是否干净（暂存、未暂存、未跟踪、冲突均为 0）
- `PUSHED`：当前分支是否与远端一致（`yes` / `no (...)`）
- `DETAIL`：改动统计、远端地址（已去除凭据）、未推送的本地分支等

发现未提交改动或未同步分支时退出码为 `1`，否则为 `0`。

## 示例

```sh
gitcheck ~/Documents/workspace
gitcheck --remote ~/Documents/workspace
gitcheck --fetch ~/Documents/workspace
```
