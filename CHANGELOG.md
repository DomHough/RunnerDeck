# Changelog

## [1.1.0](https://github.com/DomHough/RunnerDeck/compare/v1.0.1...v1.1.0) (2026-12-29)


### Features

* manage runner storage and clean workspaces at job completion ([#15](https://github.com/DomHough/RunnerDeck/issues/15)) ([733e90a](https://github.com/DomHough/RunnerDeck/commit/733e90aabda51ad8a2914e8521e735bf216eac14))
* show runs that their workflow holds back in the queue ([#17](https://github.com/DomHough/RunnerDeck/issues/17)) ([082b1ba](https://github.com/DomHough/RunnerDeck/commit/082b1ba196822f7831a87b7c91f5e8e88cb9c240))

## [1.0.1](https://github.com/DomHough/RunnerDeck/compare/v1.0.0...v1.0.1) (2026-12-29)


### Bug Fixes

* protect runner operations and validate releases across platforms ([#13](https://github.com/DomHough/RunnerDeck/issues/13)) ([3464891](https://github.com/DomHough/RunnerDeck/commit/3464891bc725eb55483c0afb86fa1e7953b392e2))

## [1.0.0](https://github.com/DomHough/RunnerDeck/releases/tag/v1.0.0) (2026-12-29)


### Features

* add searchable repository selection and runner labels ([2f15c90](https://github.com/DomHough/RunnerDeck/commit/2f15c90beef73f7a8d23b5113db9ec3dc941fe57))
* check and download public updates without GitHub sign-in ([051165d](https://github.com/DomHough/RunnerDeck/commit/051165d72784005b8a8e0187a0884d65c52b0a54))
* create several copies of a runner at once ([#8](https://github.com/DomHough/RunnerDeck/issues/8)) ([12ee39e](https://github.com/DomHough/RunnerDeck/commit/12ee39eee2b188bfb7b5d803bde4b4325fcb03a1))
* follow jobs, keep history, duplicate runners and set them up in the background ([#9](https://github.com/DomHough/RunnerDeck/issues/9)) ([4b44a86](https://github.com/DomHough/RunnerDeck/commit/4b44a86d2b1263f989e59081577024403ecde431))
* give each repository a page with its jobs, queue, runners and workflows ([#11](https://github.com/DomHough/RunnerDeck/issues/11)) ([9c9d881](https://github.com/DomHough/RunnerDeck/commit/9c9d8819e20bd671317e70f99513636de2654e01))
* implement macOS RunnerDeck ([39fe628](https://github.com/DomHough/RunnerDeck/commit/39fe6288ba04e8feb797f5d827196f4043fd9fbf))
* redesign the app and show which workflows a runner can take ([#7](https://github.com/DomHough/RunnerDeck/issues/7)) ([27b4f07](https://github.com/DomHough/RunnerDeck/commit/27b4f070a5355a5b94001f9b96bdfbbf122c1948))
* show the queue of jobs waiting for your runners ([#10](https://github.com/DomHough/RunnerDeck/issues/10)) ([2de0c31](https://github.com/DomHough/RunnerDeck/commit/2de0c31a3aa659f61ecb8b8d36ac78c239320c0d))
* sign RunnerDeck releases and install updates in the app ([#6](https://github.com/DomHough/RunnerDeck/issues/6)) ([f273f25](https://github.com/DomHough/RunnerDeck/commit/f273f25f7f9c682f25fda8ba264ecb121e4a811f))
* Windows and Linux support with GitHub sign-in ([929f785](https://github.com/DomHough/RunnerDeck/commit/929f785a0a1fce747295922691f1f2c3a0d0f757))


### Bug Fixes

* match the parsed Cargo lockfile package name in Release Please ([36d1e93](https://github.com/DomHough/RunnerDeck/commit/36d1e932d7816cf2fdcccaa5b00fc9d1fb31a680))
* sign macOS application release bundles ([8fb73f4](https://github.com/DomHough/RunnerDeck/commit/8fb73f44689a091c6d93b63faea6e80664b35172))


### Continuous Integration

* publish complete cross-platform releases with checksums ([664e71f](https://github.com/DomHough/RunnerDeck/commit/664e71f19d450e2cd149264a881f3620751cd293))
