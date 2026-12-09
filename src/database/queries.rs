// Shortwave - queries.rs
// Copyright (C) 2021-2023  Felix Häcker <haeckerfelix@gnome.org>
//
// This program is free software: you can redistribute it and/or modify
// it under the terms of the GNU General Public License as published by
// the Free Software Foundation, either version 3 of the License, or
// (at your option) any later version.
//
// This program is distributed in the hope that it will be useful,
// but WITHOUT ANY WARRANTY; without even the implied warranty of
// MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the
// GNU General Public License for more details.
//
// You should have received a copy of the GNU General Public License
// along with this program.  If not, see <https://www.gnu.org/licenses/>.

use super::models::StationEntry;
use super::schema::library;
use crate::database;
use crate::diesel::prelude::*;

macro_rules! connect_db {
    () => {
        database::connection::connection().get().unwrap()
    };
}

pub fn stations() -> Result<Vec<StationEntry>, diesel::result::Error> {
    let mut con = connect_db!();
    let entries = library::table.load::<StationEntry>(&mut con)?;
    Ok(entries)
}

pub fn insert_station(entry: StationEntry) -> Result<(), diesel::result::Error> {
    let mut con = connect_db!();
    diesel::insert_into(library::table)
        .values(entry)
        .execute(&mut *con)?;
    Ok(())
}

pub fn update_station(entry: StationEntry) -> Result<(), diesel::result::Error> {
    let mut con = connect_db!();
    diesel::replace_into(library::table)
        .values(entry)
        .execute(&mut *con)?;
    Ok(())
}

/// UUIDs of all stations that were imported from the given station list.
pub fn station_uuids_by_source(source_url: &str) -> Result<Vec<String>, diesel::result::Error> {
    let mut con = connect_db!();
    library::table
        .filter(library::source.eq(source_url))
        .select(library::uuid)
        .load::<String>(&mut con)
}

pub fn delete_station(uuid: &str) -> Result<(), diesel::result::Error> {
    let mut con = connect_db!();
    diesel::delete(library::table.filter(library::uuid.eq(uuid))).execute(&mut *con)?;
    Ok(())
}
