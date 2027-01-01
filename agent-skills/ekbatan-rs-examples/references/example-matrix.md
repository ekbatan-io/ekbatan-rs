# Example matrix

| example | database | mode | its source | the test starts |
| --- | --- | --- | --- | --- |
| `wallet-service-pg` | PostgreSQL | blocking | itself | PostgreSQL (`postgres:17-alpine`) |
| `wallet-service-async-pg` | PostgreSQL | async | itself | PostgreSQL |
| `axum-wallet-rest-pg` | PostgreSQL | blocking | itself | PostgreSQL |
| `axum-wallet-rest-async-pg` | PostgreSQL | async | itself | PostgreSQL |
| `axum-wallet-rest-mysql` | MySQL | blocking | `axum-wallet-rest-pg` | MySQL (`mysql:8.4`), TLS and a password |
| `axum-wallet-rest-async-mysql` | MySQL | async | `axum-wallet-rest-async-pg` | MySQL |
| `axum-wallet-rest-mariadb` | MariaDB | blocking | `axum-wallet-rest-pg` | MariaDB (`mariadb:11.8`), TLS and a password |
| `axum-wallet-rest-async-mariadb` | MariaDB | async | `axum-wallet-rest-async-pg` | MariaDB |
| `axum-wallet-rest-sqlite` | SQLite | blocking | `axum-wallet-rest-pg` | nothing: a file in a temporary folder |
| `axum-wallet-rest-async-sqlite` | SQLite | async | `axum-wallet-rest-async-pg` | nothing |
| `axum-wallet-rest-sharded-pg` | PostgreSQL, two shards | blocking | itself (`ekbatan.yaml`) | PostgreSQL |
| `axum-wallet-rest-async-sharded-pg` | PostgreSQL, two shards | async | itself | PostgreSQL |
| `axum-wallet-saga-pg` | PostgreSQL | blocking | itself | PostgreSQL |
| `axum-wallet-saga-async-pg` | PostgreSQL | async | itself | PostgreSQL |
| `job-worker-pg` | PostgreSQL | blocking | itself | PostgreSQL |
| `job-worker-async-pg` | PostgreSQL | async | itself | PostgreSQL |

The images are the ones CI pulls from Google's copy of Docker Hub
(`scripts/pull-test-images.sh`); locally, Docker pulls them from Docker Hub.
