# Third-party code and assets

Rusth's own code is available under the [MIT license](LICENSE). Other components retain their respective licenses.

| Component | Origin and changes | Terms |
| --- | --- | --- |
| GPUI and GPUI macros 0.3.0 | [Upstream revision](https://github.com/zed-industries/gpui/tree/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates). `vendor/gpui` uses `scopeguard` in `src/app.rs` and omits examples and benchmarks. `vendor/gpui-macros` uses `strip_prefix` in `src/derive_inspector_reflection.rs`. `src/input.rs` adapts the GPUI input example. | [Apache-2.0](assets/GPUI-LICENSE) |
| alacritty_terminal 0.26.0 | [Terminal engine](https://crates.io/crates/alacritty_terminal/0.26.0) | [Apache-2.0](assets/ALACRITTY-LICENSE) |
| Lucide | [SVG paths](https://lucide.dev/) embedded in `src/icons.rs` | [ISC and MIT](assets/LUCIDE-LICENSE) |
| Ayu Dark | Colors adapted from [Zed Industries' Ayu theme](https://github.com/zed-industries/zed/blob/56cf49bc1afe05bbc777a7df5a01f79299ab4956/assets/themes/ayu/ayu.json) for Rusth's UI and terminal | [MIT](assets/AYU-LICENSE) |
| Gruvbox Dark | Colors adapted from [Zed Industries' Gruvbox theme](https://github.com/zed-industries/zed/blob/56cf49bc1afe05bbc777a7df5a01f79299ab4956/assets/themes/gruvbox/gruvbox.json) for Rusth's UI and terminal | [MIT](assets/GRUVBOX-LICENSE) |
| Taffy 0.16.1 | [Upstream license](https://github.com/DioxusLabs/taffy/blob/d0ab9cf7344d702d2d24774d31e5237bde989c14/LICENSE) supplied separately from the crate | [MIT](assets/TAFFY-LICENSE) |
| SeaHash 4.1.0 | [Upstream license](https://gitlab.redox-os.org/redox-os/seahash/-/blob/master/LICENSE) supplied separately from the crate | [MIT](assets/SEAHASH-LICENSE) |
| option-ext 0.2.0 | Unmodified. [Download the exact source](https://crates.io/api/v1/crates/option-ext/0.2.0/download) | MPL-2.0 |

The Windows package includes `THIRD-PARTY-NOTICES.txt`. [The generator](tools/notices.py) uses the locked Windows dependency graph, includes the licenses distributed with the crates, and lists exact source URLs. The list can include procedural macros and code removed by the linker. Review new license expressions, missing notices and any modified third-party files when updating dependencies.
