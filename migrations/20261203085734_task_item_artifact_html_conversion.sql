ALTER TABLE context69.task_item_artifacts
    DROP CONSTRAINT task_item_artifacts_check,
    ADD CONSTRAINT task_item_artifacts_check CHECK (
        (kind = 'download' AND encoding = 'raw-v1')
        OR (kind = 'sections' AND encoding = 'ingest-sections-json-v1')
        OR (kind = 'html_conversion' AND encoding = 'html-inline-v1')
    );
