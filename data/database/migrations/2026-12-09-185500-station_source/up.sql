-- Source URL of stations that were imported from a station list.
-- NULL for manually added stations and for radio-browser.info stations.
ALTER TABLE library ADD COLUMN source TEXT;
