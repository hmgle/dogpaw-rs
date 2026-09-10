2026-09-10 搜索审查后续修复与验证

本轮以 `ea1f997` 为基线，修复静态搜索在历史排序影响下漏掉一步杀的问题，
并实施两项保持搜索行为的 SEE 优化。功能版本为 `b6dcfa8`，此前两个独立
提交为 `c9354be` 和 `4c6380c`。局部战术正确性和吞吐改善已经验证，整体
棋力需要结合更大规模对局判断。

**将军候选上限不再截掉立即杀着。**

复现局面：

```text
4k4/5C3/4N4/C8/9/6R2/9/4R1N2/9/5K3 w - - 0 1
```

它有 10 个合法非吃子将军步，唯一一步杀为 `a6e6`。把另外 9 个非杀着的
历史分提高后，基线在 ply=8 的静态搜索返回普通分数 4780，漏掉正确的
`MATE-9 = 28991`。独立 Pikafish 在深度 1 也确认 `a6e6` 为一步杀。

前 8 个候选继续按原来的单层将军预算搜索。对排序更靠后的候选，临时走子
检查对手是否仍有合法应手：有应手则跳过，没有应手才交给原有 qsearch
终局逻辑。这保留重复局面和 120 半回合和棋判定的既有顺序，不直接把所有
无应手节点硬编码成杀棋分。通常不超过 8 个候选的节点没有增加这项额外检查。

回归测试明确断言至少 8 个高历史分非杀着排在杀着之前，并验证正确分数、
主变、候选预算和走棋后的局面恢复。另一个测试把半回合计数设为 119，
确认溢出候选不会绕过原有和棋规则。

这是静态搜索叶节点的修复，不意味着基线从该局面进行正常根搜索时一定漏杀。
对 qsearch 的 beta 截断、单层将军预算和其他既有选择性策略，仍需分别评估。

**减少 SEE 重复计算。**

主走法选择器已经计算并保存吃子的 SEE。吃子裁剪现在直接使用该结果的符号，
避免再次验证合法性和模拟同一次交换。选择器直接返回走法条目，实际已搜索
步数和静着候选数继续由主搜索分别维护。

交换中的将帅安全检查现在只查询仍存活的敌子。缺少相应棋子时跳过炮、马、
兵、象、士的攻击计算；车攻击和将帅照面共用一次车线查询。它继续使用交换
过程中变化的占用信息，因此炮架变化、马腿变化、牵制和将帅吃回仍参与判定。

对应的 make/unmake 对照扩展到 16 条确定性序列、每条最多 96 步。验证内容
由“选出的吃回是否合法”加强为“是否选中最便宜的合法吃回者”，同类棋子
按格子顺序打破平局。该测试检查超过 1,000 次选择，作为持续回归覆盖；它
不代表穷举所有局面或证明 SEE 对所有交换分支给出博弈最优值。

**构建与搜索结果验证。**

- 74 个测试通过：引擎 64、UCCI 单元测试 4、UCCI 协议测试 6。
- 格式检查、原生 Release 和 Wasm Release 构建通过。
- 两项 SEE 优化分别通过 10 个固定深度等价样例；完整版本对 `ea1f997`
  也通过相同对照，最佳着、分数、完成深度、选择深度、节点数和 PV 全部相同。
- 等价套件包含 6 个指定深度样例、3 个深度 8 基准和带完整历史的深度 13
  悬车局面。此结果仅覆盖这些样例；新增的漏杀回归局面按设计会改变结果。

后续 `b5b6b86` 将已无生产调用的 SEE 包装器限制为测试编译，清理未使用代码
告警；清理后重新通过了全部测试、两个 Release 目标和 10 个等价样例。

复现核心检查：

```bash
cargo test --workspace --locked
cargo fmt --all -- --check
cargo build -p dogpaw-ucci --release --locked
cargo build -p dogpaw-wasm --target wasm32-unknown-unknown --release --locked
uv run python tools/validate_equivalence.py \
  --before local/search-followup/baseline-ucci \
  --after local/search-followup/targeted-see-ucci \
  --rounds 5 --json-out local/search-followup/final-comparison.json
```

上面两个二进制分别来自 `ea1f997` 和 `b6dcfa8`。在其他机器复现时，应分别
从这两个版本构建并保留二进制，再使用同一 NNUE 文件和工作目录比较。

**本机性能测量。**

环境为 Intel Core i5-8365U、Debian 13、Rust 1.97.1，原生 Release，
Threads=1、Hash=64。NNUE 为 `xiangqi-c07e94a5c7cb.nnue`，SHA-256：

```text
c07e94a5c7cbeae443ed79a8fa412875d833a7f8e04333815e39729c59d52e11
```

完整版本执行五轮 100ms/500ms 探针，交替两版运行次序；每次创建独立引擎
进程。下表为 NPS 中位数。该轮测量在构建、测试结束后、对局开始前完成。

| 局面 | 每步用时 | ea1f997 | b6dcfa8 | 变化 |
| --- | ---: | ---: | ---: | ---: |
| startpos | 100ms | 177152 | 186114 | +5.1% |
| midgame | 100ms | 257990 | 267095 | +3.5% |
| startpos | 500ms | 177298 | 182811 | +3.1% |
| midgame | 500ms | 198402 | 206633 | +4.1% |

四项比值的几何平均为 **1.0396，约提升 4.0%**。endgame 基准极少节点即
完成深度上限，未计入汇总。两项优化的独立三轮探针分别约提升 1.6% 和 2.4%；
这些是本机小样本测量，不能保证其他 CPU、编译器和局面有相同幅度。

原始环境和二进制校验值保存在 `local/search-followup/environment.json`；
完整搜索记录、五轮测速数据保存在 `local/search-followup/final-comparison.json`。

**24 局换色冒烟对局。**

`b6dcfa8` 对 `ea1f997`，两版使用相同 NNUE 和工作目录，Threads=1、Hash=64、
每步 100ms、每局清 Hash，`strength-small.txt` 中顺序取 12 个开局并换色，
seed=1。对局期间没有运行本轮编译、单元测试或性能探针。

新版结果为 **7 胜、13 和、4 负，得分率 56.25%**。脚本给出 `accept`，
Elo 点估计 +43.7、95% 区间约 -50.3 至 +137.6、LOS=0.821。样本很小、
置信区间跨过 0，尚不能据此确认 Elo 提升；`accept` 是仓库冒烟脚本的宽松
筛选门槛。11 局以将死/困毙结束、9 局重复和棋、4 局达到 60 回合规则，
没有超时、崩溃或非法着法终止。

复现命令：

```bash
bash scripts/ab_test.sh \
  --candidate-bin local/search-followup/targeted-see-ucci \
  --baseline-bin local/search-followup/baseline-ucci \
  --baseline-dir "$PWD" \
  --candidate-name b6dcfa8 --baseline-name ea1f997 \
  --pairs 12 --movetime 100ms --protocol-log \
  --out-dir local/search-followup/match
```

完整棋谱、参数和报告保存在 `local/search-followup/match/`。

**后续实验范围。**

空步裁剪的子力门槛、奇异延伸的 TT 深度窗口和适用节点仍属于棋力调参。
后续应补充有已知结果的逼着残局，记录正常迭代加深中的延伸触发率和验证
成本，再分别做消融对局。固定深度相同与 NPS 提升都不能替代统计充分的
固定用时对局；小规模 arena 结果只适合排查明显问题。
