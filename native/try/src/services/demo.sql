-- SPDX-License-Identifier: MIT
-- Copyright (C) 2026 Tsiry Sandratraina
CREATE TABLE IF NOT EXISTS demo_projects (
    code VARCHAR(24) PRIMARY KEY,
    name VARCHAR(100) NOT NULL,
    lead_name VARCHAR(80) NOT NULL
);
CREATE TABLE IF NOT EXISTS demo_tasks (
    code VARCHAR(24) PRIMARY KEY,
    project_code VARCHAR(24) NOT NULL,
    title VARCHAR(140) NOT NULL,
    status VARCHAR(20) NOT NULL,
    points INTEGER NOT NULL,
    FOREIGN KEY (project_code) REFERENCES demo_projects(code)
);
BEGIN;
INSERT INTO demo_projects (code, name, lead_name)
SELECT s.code, s.name, s.lead_name FROM (
    SELECT 'garden' AS code, 'Community garden' AS name, 'Mina' AS lead_name
    UNION ALL SELECT 'library', 'Neighborhood library', 'Sam'
    UNION ALL SELECT 'market', 'Saturday market', 'Ada'
) AS s WHERE NOT EXISTS (SELECT 1 FROM demo_projects p WHERE p.code = s.code);
INSERT INTO demo_tasks (code, project_code, title, status, points)
SELECT s.code, s.project_code, s.title, s.status, s.points FROM (
    SELECT 'G1' AS code, 'garden' AS project_code, 'Build raised beds' AS title, 'Done' AS status, 5 AS points
    UNION ALL SELECT 'G2', 'garden', 'Plant the herb border', 'In progress', 3
    UNION ALL SELECT 'L1', 'library', 'Catalog donated books', 'In progress', 5
    UNION ALL SELECT 'L2', 'library', 'Plan the reading circle', 'Open', 2
    UNION ALL SELECT 'M1', 'market', 'Confirm stallholders', 'Done', 3
    UNION ALL SELECT 'M2', 'market', 'Print the stall map', 'Open', 1
) AS s WHERE NOT EXISTS (SELECT 1 FROM demo_tasks t WHERE t.code = s.code);
INSERT INTO _unkernel_demo (version) VALUES (1);
COMMIT;
