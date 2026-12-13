# ShionType 词库与常用语模板

> 支持导入 **`.md`（主力格式）** 与 **`.txt`**。系统会自动识别「专有热词」与「常用语口令」章节，并支持动态变量与计算补全。

## 专有热词

- ShionType
- SenseVoice-Small
- Streaming Paraformer
- Qwen3.5-4B
- 骁龙 X Elite、Adreno GPU

## 常用语口令

| 触发口令 | 展开内容 | 状态 |
| --- | --- | --- |
| 日报开头 | 【日报 {{date}} {{weekday}}】\n今日完成： | 启用 |
| 今天是几号 | {{date_cn}}（{{weekday}}） | 启用 |
| 现在时间 | {{time}} | 启用 |
| 我的邮箱 | name@company.com | 启用 |
| 公司地址 | 上海市浦东新区张江科学城 100 号\n研发大楼 3 层 | 启用 |
| 今日天气 | {{weather}} | 启用 |

- 晚安祝福 -> 辛苦啦，今天早点休息！
- [ ] 请假模板：{{tomorrow_cn}} 因私请假 1 天，工作已交接。

<!--
内置无需配置即可使用的扩展能力：
1. 智能算式补全（设置页开关）：例如说出「10加21等于」或输入「10+21=」自动算出 10+21=31
2. 内置日期时间指令：说出「今天是几号」「昨天是几号」「明天几号」「前天/后天几号」「今天星期几」「现在几点」「插入天气（需开启天气缓存）」
3. 支持的动态变量：{{date}} / {{date_cn}} / {{time}} / {{time_sec}} / {{datetime}} / {{weekday}} / {{tomorrow}} / {{tomorrow_cn}} / {{tomorrow_weekday}} / {{yesterday}} / {{yesterday_cn}} / {{yesterday_weekday}} / {{weather}}
-->
