/// Why a catalogue could not be read.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// The database refused a query, or could not be reached.
    #[error("database: {0}")]
    Database(#[from] sqlx::Error),
    /// The catalogue was asked for no schema.
    #[error("no schema to introspect")]
    NoSchemas,
    /// A schema the catalogue was asked for does not exist.
    #[error("no schema is named {0}")]
    UnknownSchema(String),
    /// No role has the name the catalogue was asked for.
    #[error("no role is named {0}")]
    UnknownRole(String),
    /// The role can read two tables of one name, in two of the schemas
    /// introspected: a subject is named by its table alone.
    #[error("two readable tables are named {name}, in the schemas {} and {}: introspect one of them", schemas[0], schemas[1])]
    DuplicateSubject {
        /// The name the two tables share.
        name: String,
        /// The schemas they are in.
        schemas: [String; 2],
    },
}
