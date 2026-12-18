use super::*;
use crate::{
    skills::{self, Kind, Skill},
    view::clipped,
};

fn update(app: &Rc<App>, change: impl FnOnce(&mut Workspace)) -> Result<()> {
    let mut w = Workspace::load(&app.config)?;
    change(&mut w);
    app.save_work(&w)
}

fn show_skill(app: &Rc<App>, list: &Box, item: Skill, w: &Workspace) {
    let line = Box::new(Horizontal, 8);
    let enabled = CheckButton::new();
    enabled.set_tooltip_text(Some("Show in Ryn"));
    enabled.set_active(item.available(w));
    enabled.set_sensitive(item.issue().is_none());
    line.add(&enabled);
    let details = Box::new(Vertical, 3);
    details.add(&clipped(&format!("/{}", item.name), "section"));
    let origin = clipped(&item.source, "detail");
    origin.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
    details.add(&origin);
    details.add(&clipped(item.issue().unwrap_or(&item.description), "muted"));
    details.set_tooltip_text(Some(&format!("{}\n{}", item.source, item.description)));
    line.pack_start(&details, true, true, 0);
    list.add(&line);
    let id = item.id.clone();
    enabled.connect_toggled(clone!(@weak app=>move |b|{
        if let Err(e)=update(&app,|w|{
            if b.is_active(){w.hidden_skills.remove(&id);}else{w.hidden_skills.insert(id.clone());}
        }){
            app.error(&e);
            app.settings_page(Skills,"");
        }
    }));
    let inspect = action(&line, "Inspect");
    inspect.connect_clicked(clone!(@weak app=>move |_|{
        let dialog=gtk::Dialog::with_buttons(Some(&format!("/{}",item.name)),Some(&app.ui.window),gtk::DialogFlags::MODAL,&[("Close",gtk::ResponseType::Close)]);
        dialog.set_default_size(610,420);
        let area=dialog.content_area();
        area.set_border_width(16);
        area.set_spacing(10);
        note(&area,&item.source);
        if let Some(reason)=item.issue(){note(&area,reason);}
        let body=match &item.kind{
            Kind::Portable{body,..}=>body.as_ref(),
            _=>&item.description,
        };
        let view=editor(&area,body);
        view.set_editable(false);
        view.set_vexpand(true);
        dialog.show_all();
        dialog.run();
        dialog.close();
    }));
}

impl App {
    pub(super) fn skills_form(self: &Rc<Self>, header: &Box, form: &Box) {
        let app = self;
        let refresh = action(header, "Refresh");
        let add = action(header, "Add directory");
        let mut agents = profiles(self);
        agents[0].1 = "Portable library".into();
        let profile = select(form, "Profile", agents, "");
        let initial = self
            .folder
            .borrow()
            .as_ref()
            .filter(|p| self.registered(p))
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        let project = select(
            form,
            "Location",
            std::iter::once((String::new(), "Orchestrator".into())).chain(self.projects_list()),
            &initial,
        );
        note(
            form,
            "Choose a CLI profile to discover its commands. Portable skills send Markdown to the selected model. Only use trusted sources. Visibility changes save immediately and apply to Ryn across chats. Each CLI still controls its own tools and automatic invocation.",
        );
        let dirs = section(form, "Skill directories");
        let search = input("", "Search skills and sources");
        form.add(&search);
        let list = Box::new(Vertical, 12);
        form.add(&list);
        add.connect_clicked(clone!(@weak app,@weak refresh=>move |_|{
            let picker=gtk::FileChooserNative::new(Some("Add skill directory"),Some(&app.ui.window),gtk::FileChooserAction::SelectFolder,Some("Add directory"),Some("Cancel"));
            if picker.run()==gtk::ResponseType::Accept && let Some(path)=picker.filename(){
                match update(&app,|w|if !w.skill_dirs.contains(&path){w.skill_dirs.push(path)}){
                    Ok(())=>refresh.emit_clicked(),
                    Err(e)=>app.error(&e)
                }
            }
        }));
        for chooser in [&project, &profile] {
            chooser.connect_changed(clone!(@weak refresh=>move |_|refresh.emit_clicked()));
        }
        let keys = Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
        search.connect_changed(clone!(@weak list,@strong keys=>move |entry|{
            let query=entry.text().to_lowercase();
            for (child,key) in list.children().iter().zip(keys.borrow().iter()){
                child.set_visible(key.contains(&query));
            }
        }));
        let revision = Rc::new(std::cell::Cell::new(0u64));
        refresh.connect_clicked(clone!(@weak app,@weak project,@weak profile,@weak dirs,@weak list,@weak search=>move |refresh|{
            let version=revision.get()+1;
            revision.set(version);
            keys.borrow_mut().clear();
            clear(&dirs);
            clear(&list);
            let selected=pick(&project);
            let main=selected.is_empty();
            let folder=if main{app.data.join("orchestrator")}else{PathBuf::from(&selected)};
            let load=||->Result<_>{
                let w=Workspace::load(&app.config)?;
                let id=pick(&profile);
                let target=(!main).then_some(folder.as_path());
                let agent=if id.is_empty(){Agent::from(Profile::Native)}else{w.resolve(&app.agents.borrow(),target,&id,"")?};
                for (path,_,_) in skills::roots(agent.kind,&app.config,target){
                    note(&dirs,&crate::display_path(&path));
                }
                for path in &w.skill_dirs{
                    let row=Box::new(Horizontal,8);
                    let path=path.clone();
                    row.pack_start(&clipped(&crate::display_path(&path),"detail"),true,true,0);
                    action(&row,"Remove").connect_clicked(clone!(@weak app,@weak refresh=>move |_|{
                        match update(&app,|w|w.skill_dirs.retain(|p|*p!=path)){
                            Ok(())=>refresh.emit_clicked(),
                            Err(e)=>app.error(&e)
                        }
                    }));
                    dirs.add(&row);
                }
                dirs.show_all();
                Ok((w,skills::load(agent,folder,main,app.config.clone(),true)))
            };
            let (w,rx)=match load(){
                Ok(data)=>data,
                Err(e)=>{note(&list,&e);list.show_all();return;}
            };
            note(&list,"Finding commands…");
            list.show_all();
            let revision=revision.clone();
            let keys=keys.clone();
            glib::MainContext::default().spawn_local(clone!(@weak app,@weak list,@weak search=>async move {
                let result=rx.recv().await;
                if version!=revision.get(){return;}
                clear(&list);
                match result{
                    Ok(Ok(items)) if items.is_empty()=>note(&list,"No skills found here."),
                    Ok(Ok(items))=>{
                        for item in items{
                            keys.borrow_mut().push(format!("{} {} {}",item.name,item.source,item.description).to_lowercase());
                            show_skill(&app,&list,item,&w);
                        }
                    }
                    Ok(Err(e))=>note(&list,&e),
                    Err(_)=>note(&list,"Command discovery stopped."),
                }
                list.show_all();
                search.emit_by_name::<()>("changed",&[]);
            }));
        }));
        refresh.emit_clicked();
    }
}
