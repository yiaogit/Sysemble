# 移出仓库的原始数据

这些文件**没有删除**，已移动到实验机的 `target/reports/s18-serial-exec-raw/`，保持原相对路径。仓库里的记录只保留小摘要与片段。


补充：`raw/boot-*.json`、`raw/v2/boot-*.json`、`raw/summary.json` 的完整原文已按上表移走；仓库同名位置保留的是去掉逐轮原文的小元数据/摘要（这是为满足入库大小的派生文件，不是原始数据的替代证据）。

特别说明：`raw/round-01..05.json` 曾被补充观察 c1 覆盖；它们仍在归档中，作为覆盖事实的证据，不是 a1 的主轮记录。

| 相对路径 | 字节 | sha256 |
|---|---:|---|
| `raw/attempt1/serial-a1.log` | 78516 | `346579ab060cce62c5f186c960101297fa9d7a5f6a2c04f9b833423dcd4b8046` |
| `raw/attempt1/serial-a2.log` | 44055 | `c1b788a1849de5fa0c6a286f9a7c294d96f36fd245608c0d893853f2b7b94a84` |
| `raw/attempt1/testhost.pid` | 6 | `769687ad971210fa29b47a532c764ffab220d327e12939ab96c14b7873cc6888` |
| `raw/attempt2/boot-a1.json` | 1099069 | `700850cfb09b288429800a6418336b689a34d4d23c4ae26184eb10428b404324` |
| `raw/attempt2/round-01.json` | 217501 | `fdb5be8e744227ee1fc69a209ebb5484c4e1cc759d5eeeb159462fb9046263e6` |
| `raw/attempt2/round-02.json` | 217498 | `11749a8ce19ab0af70d905e1dfb1558999297b72061cd658a67e71cae9ab84a9` |
| `raw/attempt2/round-03.json` | 217500 | `44ad84cb3c108611edf9c4a93dc6dd53a2e2be13fb49f44f4e1f77022202ace0` |
| `raw/attempt2/round-04.json` | 217501 | `a80da8eaad638c501facfbc9506b7b49daeec5eb1756c0117646d42d8bcb1c6e` |
| `raw/attempt2/round-05.json` | 217498 | `695abae3e0fc3cd4791312b2bbf97740d8a2a3372fc89a6473ff137c5ecc9f8a` |
| `raw/attempt2/serial-a1.log` | 591003 | `3494dcd7307d2b7f815e684c0344928066859de0335a1ba96c3e560df3ef2183` |
| `raw/attempt2/serial-a2.log` | 45085 | `76db070a83cf4bbbdb26b40a9ddafc3b4e2aeeb4d6cd8f7749ecdb75957cfb0c` |
| `raw/attempt2/testhost.pid` | 6 | `cbc3ecc18cad4c83d02de8832f8583f6a470de64a10fc77b7b9055df13fa7f1c` |
| `raw/boot-a1.json` | 1293729 | `9120ae9c3d358c7ad640d5a878cf4e0b888a0c4cdc4fb8255e5a0b6a4df3f398` |
| `raw/boot-a2.json` | 1293747 | `18c93b44bcb39c894df7f2d1a29e77c970ed40301df60573d584ebbce01cde0e` |
| `raw/boot-b1.json` | 1091712 | `fa50e004f365b83fecb89194ad3012844d09fa22565390cd96d8ec86c29eb8d3` |
| `raw/boot-b2.json` | 1293859 | `dc94c54613d370301c55e8684ef51d183aae919cb29786aba188341adb7595f4` |
| `raw/boot-c1.json` | 1293638 | `d8be486a196aafb555ff8c16e3d1c271f1b46a0aa837351f7c21bec44bb23033` |
| `raw/results.json` | 7584106 | `b9fc0d12754ccf9350824714d9c91eedeb909fa3fe150979190e4e25c52f0ea3` |
| `raw/round-01.json` | 216002 | `5b46e99689efa447b3968694bd35974fa19cc8fa7e023f5d4d8d2f08a043c699` |
| `raw/round-02.json` | 216000 | `6a244ee4ec7a2c25ed82103cefae86c21d26d175185308ced2ee52bca6efb8d4` |
| `raw/round-03.json` | 418153 | `6d90b3f438f9898ba306a9b60a1e4a1a66d1b6108ccffd197c83310041a12dec` |
| `raw/round-04.json` | 215999 | `98e9fcbf8cfe1ee07b542fe7e491b4fdfc25abb6d7dbcb3e458d059ad93bda81` |
| `raw/round-05.json` | 216002 | `52b6eb624916834c15f4c693cd5417424fe83875218ab22409fe6ddf6e9f382b` |
| `raw/round-06.json` | 216003 | `2affbe64cd8425043dd6dc88c1ed9fc975f89f9ee74325d53de95933a26bbabd` |
| `raw/round-07.json` | 418153 | `232b2cbfadd5a1326f0e0248b1518c4589ef13e3954cda68897bc79c4e9e906a` |
| `raw/round-08.json` | 216002 | `e94c14608d9a6fd2f129f83b68d075a78b38dd89c3ee4736c3212d274fbbf713` |
| `raw/round-09.json` | 216003 | `a1c6d47f7d1730e806baf28fd3f6ea82f5ffc55348a5b6175191ef039f07bfc0` |
| `raw/round-10.json` | 216014 | `a89febd6168a93dfb57a2c371fe1dcea25723b6305a0afcb7da9c29a0b222cfa` |
| `raw/round-11.json` | 216016 | `8c027279fb644f51a574e0a8a70b2f9f2285f565cde9d67580309b144bf715bc` |
| `raw/round-12.json` | 216016 | `e6449a31cd719193ae4b394e277a7c13e0b90b801e17aceabae751aa8ea05057` |
| `raw/round-13.json` | 216016 | `eee37318fe52bf2fbcd6542bddb6b27272ba7831b88725882f4793a126eac5e9` |
| `raw/round-14.json` | 216014 | `9a054834fc777a4daf35bf7c2d563614fb2c4791098ba4266bc053766d7bbc0b` |
| `raw/round-15.json` | 216012 | `0bf24710a31df725061e44f6f7deb1d16ef59ef4e0b37d53c7e12b36f5961f63` |
| `raw/round-16.json` | 216016 | `8eabe6e1f978aaeb7064840f93beaf802fe8d679ebc4fac8716ccff62bdfc163` |
| `raw/round-17.json` | 418166 | `7b0da2fd16a95138ec9b6e8af183e2b5780e406a8fd0752bfe6743002aff83ce` |
| `raw/round-18.json` | 216014 | `9b13f190ab80e3aefc90493a7cd3c59c35ce41279d700d992b50fa4e9d2f158d` |
| `raw/round-19.json` | 216015 | `b444d035f4fd7fda23cac186c7019f6a3a67c2492d48eb3d2aa6650d114cfbb6` |
| `raw/round-20.json` | 216015 | `0ce59ea70c6a99c11988b8a228355ae84e07495c276d780a1ccffa1be7aa18f5` |
| `raw/serial-a1.log` | 592093 | `215521fab88715f98af8608e614d09154ac0011204b0daa7051dd37aafa93a94` |
| `raw/serial-a2.log` | 584591 | `37c7f8f813a0d33c40d5b66a35224a345c809a2ddb2962a901c35fca0114476a` |
| `raw/serial-b1.log` | 590317 | `5a366a0f2fedbc77edaf1e9f1d12477b08f2de23e3dac561cf54b71ecf146e9a` |
| `raw/serial-b2.log` | 584155 | `5956aaac7e6e8ce76e6a2395b53f9c832c524b35b275fa176df02f8050277c32` |
| `raw/serial-c1.log` | 590967 | `1363c545125bd199eae5dac956455a5b7654348ffa751874866e420c6d5bb1da` |
| `raw/summary.json` | 7607769 | `9cc912aab6dfcf421cd2519155e47c7e083bb342043ccb1ab76b8209ffb97d75` |
| `raw/testhost.pid` | 6 | `d956e01095ed6b7e0c36c8c4da6c1dacf6491d64de5e15f2481400a837ce7c9d` |
| `raw/v2-attempt1/serial-a1.log` | 80350 | `6d84e8486d5b5a71dfd1b1ce51ae81c9b27ac39db83e0fd2143b71f08a760495` |
| `raw/v2-attempt1/testhost.pid` | 6 | `f4d98188676f089dcd7b53361c388bd0d85601c7e5ef49f347f6b10231050c8b` |
| `raw/v2-attempt2/serial-a1.log` | 80850 | `fadaf30c6ac7c564d5164dd5192c46728f29c4b27084af02710552f7753fa38d` |
| `raw/v2-attempt2/testhost.pid` | 6 | `fd76dc518d3de32beb948e082617d70737cf70b038b0e43d8f8f2393d22c8b3e` |
| `raw/v2/a1-01.json` | 218235 | `d5d53fd0dc4c1762bf927d3293c60faa0a34adc8aec550112d6b794dd5889b61` |
| `raw/v2/a1-02.json` | 218231 | `a65fcbe9a13173f52370ef94ebda8146b0332be70743afdb4e7b58258c7123bb` |
| `raw/v2/a1-03.json` | 218235 | `8cad9b5eba86a3732e2296aec0161c4a8e8e2251d57a713be2b9becbaac194a3` |
| `raw/v2/a1-04.json` | 218234 | `1af231e56a657f63f68de6458dca01c813691e8d2b7bcfac840a738000c394d2` |
| `raw/v2/a1-05.json` | 218234 | `6dc6c23afb77fba874b7ee38c277136568df3e313754129ed231c1aca29196ca` |
| `raw/v2/a2-01.json` | 218235 | `8db3feaa11e4399d45450a39fb68b0b339ed64c130c3c5f81b77f7734410dc43` |
| `raw/v2/a2-02.json` | 218233 | `37b34d3742be46ae2fe16c98aab5552bbb30df628b2cb0362c5ebb9e15c5d4f4` |
| `raw/v2/a2-03.json` | 218234 | `761c6ffe8c7d0828e9102f861876114f19b2a44475401b81dd5d82cd69250e98` |
| `raw/v2/a2-04.json` | 218233 | `19f61a749012f998d10fc89b468e5b6536e49af56d13d066204643869bd2f18b` |
| `raw/v2/a2-05.json` | 218248 | `db0881765f51bcd0d1352fa2093d401d27fc7192f5ceba39f0168c60d378aa3c` |
| `raw/v2/b1-01.json` | 218246 | `3bf2e6ce89ec2eeafcab9e5952ac106aee26f997855fb4120511668430c8f2e8` |
| `raw/v2/b1-02.json` | 218249 | `5b2695ee3e75473e629c017911eaca2890ea48bb0258d0537aee61cd49a27122` |
| `raw/v2/b1-03.json` | 218249 | `7ac1201a1e62030d642bab9340ddadccb9cd1d76a1b663647ce15572ed91f8e4` |
| `raw/v2/b1-04.json` | 218247 | `7cc196091e78fcc590e4c053c2cd817b31d0c0ebcbf204e18db122091c790b2a` |
| `raw/v2/b1-05.json` | 218247 | `c2c21a37eaf2defdee6335ac0ec7d38d34389118337ca0d98113e0620b31b813` |
| `raw/v2/b2-01.json` | 218249 | `936357f7b9d78b4a4d299fa875e7d2f73598caf65948fe4f21dccf3a709ba09d` |
| `raw/v2/b2-02.json` | 218246 | `553c362e3077034c4959caad2803f0b85dde92d1b46b7ac7aad1fd0c3134e75d` |
| `raw/v2/b2-03.json` | 218249 | `e8ab21aa8d10b58d657f232840e9686996bb612bc68aa5e3f675a2487122d9da` |
| `raw/v2/b2-04.json` | 218248 | `e13d844930bdf75791762e115a538d452385b84ebca3997bca3c3851025c7cb3` |
| `raw/v2/b2-05.json` | 218246 | `e2bd0bb9ca5ae6d073aaa847a597671d6535950d652181ea4e23883818bf2a44` |
| `raw/v2/boot-a1.json` | 1101973 | `76bf914d0be2bb7dc51c8974bf4c1f26b22d3e24725a78c441a5898e1c42549b` |
| `raw/v2/boot-a2.json` | 1102011 | `81ea5f8af445df0de2056816116559576a3401252bea0edc5235bf0299b07037` |
| `raw/v2/boot-b1.json` | 1102112 | `95a4c7b2169660e7557550e9f606ec2517cca19e017458f0b68173f64f9494c0` |
| `raw/v2/boot-b2.json` | 1102115 | `28eeff53cb5aaf267f2ec915be90737ca050b84accc361606da8be3e03b9dd2c` |
| `raw/v2/serial-a1.log` | 594288 | `23493d3ce61e55ce8fce76cd1e6b580e90a029b6fd9373e8987956f5afa16836` |
| `raw/v2/serial-a2.log` | 587455 | `91c9d20e0e06923a92dc0199cb7cc17d21be319d0f3987a0b98bfcb070cd1a87` |
| `raw/v2/serial-b1.log` | 594377 | `0a270b469ee4c2c67f4030e581541cb9a37d097b8f3c2a30783a0dd3b6168d50` |
| `raw/v2/serial-b2.log` | 588878 | `048aaf91cd029f8d5eb9e5b28b03e7132a31f6c272c5073e7f44761e0a6dee82` |
| `raw/v2/serial-noise.log` | 89899 | `ac515db0ab676368e5c899c094a3c0d20bd6ade6b12d1d6b64fab2a5797cc3e4` |
| `raw/v2/testhost.pid` | 6 | `d0cd4eb4fa62bbe2679f44433f002b7c11e37cfdf35a3784d901dd5e39a2c786` |
