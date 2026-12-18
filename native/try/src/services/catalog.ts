// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina

export interface Service {
    name: string;
    image: string;
    containerId?: string;
    versions: string[];
    port: number;
    extraPorts?: number[];
    memoryMiB?: number;
    cpus?: number;
    diskGiB?: number;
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
        note: "Forward port 5555 to localhost:5555. Uses the local database when opened from its service tab, or SQLite in a standalone tab.",
    },
    {
        name: "Drizzle Gateway", image: "ghcr.io/drizzle-team/gateway", versions: ["1.8.0", "1.7.0"], port: 4983,
        note: "Forward port 4983. Start registers the local database automatically. Standalone Gateway includes PostgreSQL. Read the login password with cat /etc/drizzle-gateway.pass in the service terminal.",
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
    {
        name: "Consul", image: "hashicorp/consul", versions: ["1.21.5"], port: 8500,
        args: ["agent", "-dev", "-client=0.0.0.0"], note: "HTTP API and UI. Development mode keeps state in memory.",
    },
    {
        name: "etcd", image: "quay.io/coreos/etcd", versions: ["v3.6.6"], port: 2379,
        args: ["/usr/local/bin/etcd", "--listen-client-urls=http://0.0.0.0:2379", "--advertise-client-urls=http://127.0.0.1:2379", "--data-dir=/etcd-data"],
    },
    {
        name: "Couchbase", image: "couchbase", versions: ["community-8.0.0", "community-7.6.2"], port: 8091,
        extraPorts: [8092, 8093, 8094, 11210], memoryMiB: 2048, note: "Forward port 8091 to configure a single-node cluster in the web console.",
    },
    {
        name: "CouchDB", image: "couchdb", versions: ["3.5.4", "3.5.3"], port: 5984,
        env: ["COUCHDB_USER=admin", "COUCHDB_PASSWORD=sandbox"], note: "Open /_utils/ and choose single-node setup. Development login: admin / sandbox.",
    },
    {
        name: "CrateDB", image: "crate", versions: ["6.5.3", "6.4.8"], port: 4200, extraPorts: [5432],
        env: ["CRATE_HEAP_SIZE=512m"], args: ["crate", "-Cdiscovery.type=single-node"], memoryMiB: 2048,
    },
    { name: "DoltDB", image: "dolthub/dolt-sql-server", versions: ["2.8.4", "2.8.3"], port: 3306, env: ["DOLT_ROOT_PASSWORD=sandbox"] },
    {
        name: "DynamoDB Local", image: "amazon/dynamodb-local", versions: ["3.3.2", "3.3.1"], port: 8000,
        args: ["-jar", "DynamoDBLocal.jar", "-sharedDb", "-dbPath", "."], note: "Set your AWS CLI endpoint URL to http://127.0.0.1:8000 and supply local development credentials.",
    },
    { name: "HiveMQ", image: "hivemq/hivemq-ce", versions: ["2026.6", "2026.5"], port: 1883, memoryMiB: 2048, note: "MQTT broker, Community Edition." },
    {
        name: "Kafka", image: "apache/kafka", versions: ["4.4.0", "4.3.2"], port: 9092,
        env: ["KAFKA_HEAP_OPTS=-Xms256m -Xmx512m"], memoryMiB: 2048, note: "Single-node KRaft broker. Use localhost:9092 as the bootstrap address.",
    },
    {
        name: "K3s", image: "rancher/k3s", versions: ["v1.36.8-k3s1"], port: 6443, memoryMiB: 2048, cpus: 2, diskGiB: 8,
        args: ["server", "--snapshotter=native", "--flannel-backend=host-gw", "--disable=traefik", "--disable=servicelb"],
        note: "Kubernetes API on 6443. Kernels without CPU or memory cgroups run the control plane only.",
    },
    { name: "MailCatcher", image: "sj26/mailcatcher", versions: ["v0.11.0", "v0.10.0"], port: 1080, extraPorts: [1025], note: "Read mail in the web UI on 1080. Send SMTP to 1025." },
    { name: "Mailpit", image: "axllent/mailpit", versions: ["v1.35.1", "v1.35.0"], port: 8025, extraPorts: [1025], note: "Read mail in the web UI on 8025. Send SMTP to 1025." },
    { name: "Memcached", image: "memcached", versions: ["1.6.47-alpine"], port: 11211 },
    { name: "NATS", image: "nats", versions: ["2.15.4-alpine"], port: 4222, extraPorts: [8222], args: ["-js", "-sd", "/data", "-m", "8222"] },
    {
        name: "OpenLDAP", image: "osixia/openldap", versions: ["1.5.0"], port: 389,
        env: ["LDAP_DOMAIN=sandbox.test", "LDAP_ORGANISATION=Sandbox", "LDAP_ADMIN_PASSWORD=sandbox"],
        note: "Bind DN: cn=admin,dc=sandbox,dc=test. Development password: sandbox.",
    },
    { name: "Presto", image: "prestodb/presto", versions: ["0.300", "0.299"], port: 8080, memoryMiB: 3072, diskGiB: 8 },
    {
        name: "Pulsar", image: "apachepulsar/pulsar", versions: ["4.0.14", "4.0.13"], port: 6650, extraPorts: [8080],
        args: ["bin/pulsar", "standalone", "--advertised-address", "localhost"], env: ["PULSAR_MEM=-Xms256m -Xmx512m -XX:MaxDirectMemorySize=256m"], memoryMiB: 2048,
    },
    {
        name: "QuestDB", image: "questdb/questdb", versions: ["10.3.0", "10.2.0"], port: 9000,
        extraPorts: [8812, 9009], note: "Web console on 9000 and PostgreSQL wire protocol on 8812.",
    },
    {
        name: "Neo4j", image: "neo4j", versions: ["5.26.35-community"], port: 7474, extraPorts: [7687],
        env: ["NEO4J_AUTH=neo4j/sandbox-dev", "NEO4J_server_memory_heap_initial__size=256m", "NEO4J_server_memory_heap_max__size=512m", "NEO4J_server_memory_pagecache_size=128m"],
        memoryMiB: 2048, note: "Browser on 7474, Bolt on 7687. Development login: neo4j / sandbox-dev.",
    },
    { name: "S3Mock", image: "adobe/s3mock", versions: ["5.2.3", "5.2.2"], port: 9090, env: ["COM_ADOBE_TESTING_S3MOCK_STORE_INITIAL_BUCKETS=sandbox"], note: "Use HTTP port 9090 and path-style S3 requests." },
    {
        name: "Temporal", image: "temporalio/temporal", versions: ["1.10.2", "1.10.1"], port: 7233, extraPorts: [8233],
        args: ["server", "start-dev", "--ip", "0.0.0.0", "--ui-ip", "0.0.0.0", "--db-filename", "/tmp/temporal.sqlite"], note: "SDK endpoint on 7233 and Temporal UI on 8233.",
    },
    { name: "Timeplus", image: "timeplus/proton", versions: ["3.0.33", "3.0.32"], port: 8123, extraPorts: [8463, 3218], memoryMiB: 2048, note: "Timeplus Proton streaming SQL engine. Native SQL on 8463." },
    { name: "Trino", image: "trinodb/trino", versions: ["484", "483"], port: 8080, memoryMiB: 3072, diskGiB: 8 },
    {
        name: "Vault", image: "hashicorp/vault", versions: ["1.20.4"], port: 8200,
        env: ["VAULT_DEV_ROOT_TOKEN_ID=sandbox", "VAULT_DEV_LISTEN_ADDRESS=0.0.0.0:8200", "SKIP_SETCAP=1"], args: ["server", "-dev"],
        note: "Development token: sandbox. Development mode resets secrets on stop.",
    },
    {
        name: "Weaviate", image: "semitechnologies/weaviate", versions: ["1.35.0", "1.34.0"], port: 8080, extraPorts: [50051],
        env: ["AUTHENTICATION_ANONYMOUS_ACCESS_ENABLED=true", "PERSISTENCE_DATA_PATH=/var/lib/weaviate", "CLUSTER_HOSTNAME=sandbox", "DEFAULT_VECTORIZER_MODULE=none"],
    },
    { name: "RethinkDB", image: "rethinkdb", versions: ["2.4.4-bookworm-slim", "2.4.3"], port: 28015 },
];

export const unavailableServices: Record<string, string | undefined> = {
    TigerBeetle: "TigerBeetle requires io_uring. This Debian sandbox kernel has it disabled.",
};
