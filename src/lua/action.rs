//! `oxin.action` — the built-in actions a chord or gesture can be bound to.
//!
//! An action is carried as userdata wrapping the real `Action`, not as a
//! string the host re-parses. That means a mistyped action is caught where it
//! is written rather than where it is used, which matters more than it looks:
//! `oxin.keys["MOD+q"] = oxin.action.clsoe` would otherwise evaluate to `nil`
//! and *silently unbind* the key, since `nil` is how a config removes a
//! binding. So `__index` raises on a name that does not exist.

use luna::{Callback, CallbackReturn, Context, Error, IntoValue, Table, UserData, Value};

use crate::config::names::{action_names, direction, workspace_number, PLAIN_ACTIONS};
use crate::config::{Action, Direction, MonitorLayout};

/// Wrap an `Action` as a Lua value.
pub(crate) fn wrap<'gc>(ctx: Context<'gc>, action: Action) -> Value<'gc> {
    UserData::new_static(&ctx, action).into_value(ctx)
}

/// Read an `Action` back out, if that is what this value is.
pub(crate) fn unwrap(value: Value<'_>) -> Option<Action> {
    match value {
        Value::UserData(ud) => ud.downcast_static::<Action>().ok().cloned(),
        _ => None,
    }
}

/// Build the `oxin.action` table.
pub(crate) fn build<'gc>(ctx: Context<'gc>) -> Result<Table<'gc>, Error<'gc>> {
    let action = Table::new(&ctx);

    for (name, act) in PLAIN_ACTIONS {
        action.set_raw(&ctx, (*name).into_value(ctx), wrap(ctx, act.clone()))?;
    }

    action.set_field(
        ctx,
        "spawn",
        Callback::from_fn(&ctx, |ctx, _, mut stack| {
            let cmd: luna::String = stack.consume(ctx)?;
            let cmd = String::from_utf8_lossy(cmd.as_bytes()).into_owned();
            stack.replace(ctx, wrap(ctx, Action::Spawn(cmd)));
            Ok(CallbackReturn::Return)
        }),
    );

    // By name, not by table: the entry it toggles lives in
    // `oxin.scratchpads`, so it can be defined after the binding, or replaced
    // by a plugin, and the binding follows.
    action.set_field(
        ctx,
        "scratchpad",
        Callback::from_fn(&ctx, |ctx, _, mut stack| {
            let name: luna::String = stack.consume(ctx)?;
            let name = String::from_utf8_lossy(name.as_bytes()).into_owned();
            stack.replace(ctx, wrap(ctx, Action::Scratchpad(name)));
            Ok(CallbackReturn::Return)
        }),
    );

    // `oxin.action.monitor_layout("toggle")`: side by side, stacked, or
    // whichever it isn't now.
    action.set_field(
        ctx,
        "monitor_layout",
        Callback::from_fn(&ctx, |ctx, _, mut stack| {
            let word: luna::String = stack.consume(ctx)?;
            let word = String::from_utf8_lossy(word.as_bytes()).into_owned();
            let layout = match word.as_str() {
                "toggle" => None,
                other => match MonitorLayout::from_name(other) {
                    Some(layout) => Some(layout),
                    None => {
                        return Err(Error::from_value(
                            ctx.intern(
                                format!(
                                    "oxin.action.monitor_layout: expected \"right\", \"above\" \
                                     or \"toggle\", got {word:?}"
                                )
                                .as_bytes(),
                            )
                            .into_value(ctx),
                        ))
                    }
                },
            };
            stack.replace(ctx, wrap(ctx, Action::MonitorLayout(layout)));
            Ok(CallbackReturn::Return)
        }),
    );

    directional(ctx, action, "focus", Action::MoveFocus)?;
    directional(ctx, action, "move", Action::MoveWindow)?;
    directional(ctx, action, "resize", Action::ResizeWindow)?;

    workspace_taking(ctx, action, "workspace", Action::Workspace)?;
    move_to_workspace(ctx, action)?;
    follow_taking(ctx, action, "move_to_special", |follow| {
        Action::MoveToSpecial { follow }
    })?;
    follow_taking(ctx, action, "move_to_workspace_next", |follow| {
        Action::MoveToWorkspaceNext { follow }
    })?;
    follow_taking(ctx, action, "move_to_workspace_prev", |follow| {
        Action::MoveToWorkspacePrevious { follow }
    })?;

    // Reading a name that is not here is a mistake, not a `nil`.
    let meta = Table::new(&ctx);
    meta.set_field(
        ctx,
        "__index",
        Callback::from_fn(&ctx, |ctx, _, mut stack| {
            let (_, key): (Table, Value) = stack.consume(ctx)?;
            let name = match key {
                Value::String(s) => String::from_utf8_lossy(s.as_bytes()).into_owned(),
                other => other.type_name().to_owned(),
            };
            Err(Error::from_value(
                ctx.intern(
                    format!("oxin.action has no {name:?}. Actions {}.", action_names()).as_bytes(),
                )
                .into_value(ctx),
            ))
        }),
    );
    action.set_metatable(ctx, Some(meta));

    Ok(action)
}

/// `oxin.action.focus("left")` and friends.
fn directional<'gc>(
    ctx: Context<'gc>,
    action: Table<'gc>,
    name: &'static str,
    make: fn(Direction) -> Action,
) -> Result<(), Error<'gc>> {
    action.set_field(
        ctx,
        name,
        Callback::from_fn(&ctx, move |ctx, _, mut stack| {
            let dir: luna::String = stack.consume(ctx)?;
            let dir = String::from_utf8_lossy(dir.as_bytes()).into_owned();
            let dir = match direction(&dir) {
                Some(d) => d,
                None => {
                    return Err(Error::from_value(
                        ctx.intern(
                            format!(
                                "oxin.action.{name}: expected \"left\", \"right\", \"up\" or \
                                 \"down\", got {dir:?}"
                            )
                            .as_bytes(),
                        )
                        .into_value(ctx),
                    ))
                }
            };
            stack.replace(ctx, wrap(ctx, make(dir)));
            Ok(CallbackReturn::Return)
        }),
    );
    Ok(())
}

/// `oxin.action.workspace(3)`. Workspaces are 1-based in a config, the way Lua
/// counts and the way the old `.conf` format did; the enum is 0-based.
fn workspace_taking<'gc>(
    ctx: Context<'gc>,
    action: Table<'gc>,
    name: &'static str,
    make: fn(usize) -> Action,
) -> Result<(), Error<'gc>> {
    action.set_field(
        ctx,
        name,
        Callback::from_fn(&ctx, move |ctx, _, mut stack| {
            let n: i64 = stack.consume(ctx)?;
            let id =
                workspace_number(n).map_err(|m| raise(ctx, format!("oxin.action.{name}: {m}")))?;
            stack.replace(ctx, wrap(ctx, make(id)));
            Ok(CallbackReturn::Return)
        }),
    );
    Ok(())
}

/// A move that takes no number, `oxin.action.move_to_special` say: as the
/// plain action it is, it follows the window; called,
/// `oxin.action.move_to_special({ follow = false })`, it is the same move
/// staying put. (A function would be a Lua binding when bound bare, doing
/// nothing.)
fn follow_taking<'gc>(
    ctx: Context<'gc>,
    action: Table<'gc>,
    name: &'static str,
    make: fn(bool) -> Action,
) -> Result<(), Error<'gc>> {
    let plain = UserData::new_static(&ctx, make(true));
    let meta = Table::new(&ctx);
    meta.set_field(
        ctx,
        "__call",
        Callback::from_fn(&ctx, move |ctx, _, mut stack| {
            let (_, options): (Value, Value) = stack.consume(ctx)?;
            let follow = follow_option(ctx, name, options)?;
            stack.replace(ctx, wrap(ctx, make(follow)));
            Ok(CallbackReturn::Return)
        }),
    );
    plain.set_metatable(ctx, Some(meta));
    action.set_raw(&ctx, name.into_value(ctx), plain.into_value(ctx))?;
    Ok(())
}

/// `oxin.action.move_to_workspace(3)` follows the window there, as Hyprland's
/// `movetoworkspace` does; `oxin.action.move_to_workspace(3, { follow =
/// false })` leaves it and stays, as its `movetoworkspacesilent` does.
fn move_to_workspace<'gc>(ctx: Context<'gc>, action: Table<'gc>) -> Result<(), Error<'gc>> {
    const NAME: &str = "move_to_workspace";
    action.set_field(
        ctx,
        NAME,
        Callback::from_fn(&ctx, |ctx, _, mut stack| {
            let (n, options): (i64, Value) = stack.consume(ctx)?;
            let workspace =
                workspace_number(n).map_err(|m| raise(ctx, format!("oxin.action.{NAME}: {m}")))?;
            let follow = follow_option(ctx, NAME, options)?;
            stack.replace(
                ctx,
                wrap(ctx, Action::MoveToWorkspace { workspace, follow }),
            );
            Ok(CallbackReturn::Return)
        }),
    );
    Ok(())
}

/// The `{ follow = ... }` options table a window move takes: follow unless
/// it says `follow = false`, and an error for anything else in it.
fn follow_option<'gc>(
    ctx: Context<'gc>,
    name: &str,
    options: Value<'gc>,
) -> Result<bool, Error<'gc>> {
    Ok(match options {
        Value::Nil => true,
        Value::Table(t) => {
            // A misspelt option would otherwise be a silent default.
            for (key, _) in t.iter(ctx) {
                if !matches!(key, Value::String(s) if s.as_bytes() == b"follow") {
                    return Err(raise(
                        ctx,
                        format!(
                            "oxin.action.{name}: unknown option {}; the only one is \
                             `follow`",
                            key.display()
                        ),
                    ));
                }
            }
            match t.get_value(ctx, "follow") {
                Value::Nil => true,
                Value::Boolean(b) => b,
                other => {
                    return Err(raise(
                        ctx,
                        format!(
                            "oxin.action.{name}: follow must be true or false, got a {}",
                            other.type_name()
                        ),
                    ))
                }
            }
        }
        other => {
            return Err(raise(
                ctx,
                format!(
                    "oxin.action.{name}: its options are a table ({{ follow = false }}), \
                     got a {}",
                    other.type_name()
                ),
            ))
        }
    })
}

fn raise<'gc>(ctx: Context<'gc>, message: String) -> Error<'gc> {
    Error::from_value(ctx.intern(message.as_bytes()).into_value(ctx))
}
