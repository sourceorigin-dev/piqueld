-- How a build produced its image, recorded as it succeeds: the platform it
-- built for, the build machine's BuildKit endpoint (NULL on the host), and
-- the JSON array of every image it pulled (`FROM`, `COPY --from`,
-- `# syntax`), each pinned to its digest, such as
-- `alpine:3.20@sha256:<digest>`. NULL for job runs, reused images, and
-- earlier builds.
ALTER TABLE builds ADD COLUMN platform TEXT;
ALTER TABLE builds ADD COLUMN builder TEXT;
ALTER TABLE builds ADD COLUMN base_images_json TEXT
    CHECK (base_images_json IS NULL OR json_valid(base_images_json));
