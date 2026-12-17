// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina

export interface Service {
    name: string;
    image: string;
    containerId?: string;
    versions: string[];
    port: number;
    args?: string[];
    env?: string[];
    note?: string;
    server?: "quack";
    native?: { pkg: string; init: string };
}

// Each container keeps its own writable layer and Docker volumes across stops.
// Host ports are published on Debian loopback only. Commands are passed as argv.
export const services: Service[] = [
    {
        name: "PostgreSQL",
        image: "postgres",
        versions: ["19", "18", "17", "19-alpine", "18-alpine", "17-alpine", "16-alpine"],
        port: 5432,
        env: ["POSTGRES_HOST_AUTH_METHOD=trust"],
        native: { pkg: "postgresql", init: "postgresql" },
    },
    {
        name: "DuckDB", server: "quack", image: "duckdb/duckdb", versions: ["2.0.1"], port: 9494,
        note: "Open another terminal with + and run duckdb-2.0.1 -connect.",
    },
    {
        name: "Garage S3", image: "dxflrs/garage", containerId: "garage",
        versions: ["v2.6.0"], port: 3900, args: ["/garage", "server", "--single-node", "--default-bucket"],
        note: "In the service terminal, run source /etc/garage-s3.env. The bucket is sandbox and the region is garage.",
    },
    {
        name: "MySQL", containerId: "mysql-server",
        image: "mysql",
        versions: ["8.4", "9"],
        port: 3306,
        env: ["MYSQL_ALLOW_EMPTY_PASSWORD=yes"],
    },
    {
        name: "Prisma Studio", image: "prisma", versions: ["7.10.1"], port: 5555,
        note: "Forward port 5555 to localhost:5555. Starts with SQLite. To use PostgreSQL or MySQL, edit ~/.config/prisma-studio/url in the service terminal and restart.",
    },
    {
        name: "Drizzle Gateway", image: "ghcr.io/drizzle-team/gateway", versions: ["1.8.0", "1.7.0"], port: 4983,
        note: "Forward port 4983, then add a database in the web UI. Read the login password with cat /etc/drizzle-gateway.pass in the service terminal.",
    },
    { name: "MongoDB", image: "mongo", versions: ["8", "7"], port: 27017 },
    {
        name: "Redis",
        image: "redis",
        versions: ["8-alpine", "7-alpine"],
        port: 6379,
        native: { pkg: "redis-server", init: "redis-server" },
        args: ["redis-server", "--appendonly", "yes"],
    },
    {
        name: "DragonflyDB",
        image: "ghcr.io/dragonflydb/dragonfly",
        versions: ["v1.27.1", "v1.26.2"],
        port: 6379,
        args: ["dragonfly", "--force_epoll", "--proactor_threads=1"],
    },
    { name: "RabbitMQ", image: "rabbitmq", versions: ["4", "3.13"], port: 5672 },
    {
        name: "MariaDB",
        image: "mariadb",
        versions: ["11.4", "10.11"],
        port: 3306,
        env: ["MARIADB_ALLOW_EMPTY_ROOT_PASSWORD=yes"],
        native: { pkg: "mariadb-server", init: "mariadb" },
    },
    { name: "Caddy", image: "caddy", versions: ["2.9-alpine", "2.8-alpine"], port: 80 },
    { name: "NGINX", image: "nginx", versions: ["1.28-alpine", "1.26-alpine"], port: 80 },
    {
        name: "CockroachDB",
        image: "cockroachdb/cockroach",
        versions: ["v25.1.0", "v24.3.0"],
        port: 26257,
        args: ["start-single-node", "--insecure", "--cache=64MiB", "--max-sql-memory=64MiB"],
    },
    { name: "Meilisearch", image: "getmeili/meilisearch", versions: ["v1.12", "v1.11"], port: 7700 },
    {
        name: "Typesense",
        image: "typesense/typesense",
        versions: ["28.0", "27.1"],
        port: 8108,
        args: ["--data-dir=/tmp", "--api-key=sandbox"],
        note: "API key: sandbox.",
    },
    { name: "Chroma", image: "chromadb/chroma", versions: ["1.0.0", "0.6.3"], port: 8000, env: ["IS_PERSISTENT=TRUE"] },
    { name: "Databend", image: "datafuselabs/databend", versions: ["v1.2.680", "v1.2.925-patch-16"], port: 8000 },
    {
        name: "YugabyteDB",
        image: "yugabytedb/yugabyte",
        versions: ["2025.2.9.1-b3", "2024.2.0.0-b145"],
        port: 5433,
        args: ["bin/yugabyted", "start", "--daemon=false", "--listen=0.0.0.0"],
    },
    { name: "Vearch", image: "vearch/vearch", versions: ["3.5.9", "3.5.8"], port: 9001 },
    {
        name: "TimescaleDB",
        image: "timescale/timescaledb",
        versions: ["latest-pg17", "latest-pg16"],
        port: 5432,
        env: ["POSTGRES_HOST_AUTH_METHOD=trust"],
    },
    {
        name: "TiDB",
        image: "pingcap/tidb",
        versions: ["v8.5.0", "v8.1.0"],
        port: 4000,
        args: ["--store=unistore", "--path=/tmp/tidb"],
    },
    {
        name: "SpiceDB",
        image: "authzed/spicedb",
        versions: ["v1.39.0", "v1.38.0"],
        port: 50051,
        args: ["serve", "--grpc-preshared-key=sandbox", "--datastore-engine=memory"],
        note: "Development key: sandbox. The in-memory datastore resets on stop.",
    },
    {
        name: "SurrealDB",
        image: "surrealdb/surrealdb",
        versions: ["v2.2.0", "v2.1.0"],
        port: 8000,
        args: ["start", "--bind", "0.0.0.0:8000", "rocksdb:/tmp/sandbox.db"],
    },
    {
        name: "ScyllaDB",
        image: "scylladb/scylla",
        versions: ["6.2", "6.1"],
        port: 9042,
        args: ["--smp", "1", "--memory", "512M", "--overprovisioned", "1", "--developer-mode", "1"],
    },
    { name: "Qdrant", image: "qdrant/qdrant", versions: ["v1.13.0", "v1.12.0"], port: 6333 },
    {
        name: "Cassandra",
        image: "cassandra",
        versions: ["5.0", "4.1"],
        port: 9042,
        env: ["MAX_HEAP_SIZE=384M", "HEAP_NEWSIZE=64M"],
    },
    { name: "ClickHouse", image: "clickhouse/clickhouse-server", versions: ["25.3", "24.8"], port: 8123 },
    { name: "ArangoDB", image: "arangodb", versions: ["3.12", "3.11"], port: 8529, env: ["ARANGO_NO_AUTH=1"] },
    { name: "RethinkDB", image: "rethinkdb", versions: ["2.4.4-bookworm-slim", "2.4.3"], port: 28015 },
];

export const unavailableServices: Record<string, string | undefined> = {
    "SQL Server": "Microsoft SQL Server requires a Linux x86-64 host. This Debian sandbox runs ARM64.",
    TigerBeetle: "TigerBeetle requires io_uring. This Debian sandbox kernel has it disabled.",
};
